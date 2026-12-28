"""Training and parsing with any grammar of the parser's format: the
supertagger, the disambiguation model and the analysis of word sequences
into derivations with their signs (feature structures).

A grammar (its grammar.toml, see docs/grammar-format.md) needs `[parse]` and
`[semantics]`, not the `[output]` of the Enju grammar.  The training data
(data.py) is sentences of words with their gold lexical entries for the
supertagger (`TaggedSentence`, read_tagged), and with their gold derivations
for the disambiguation model (`TreebankSentence`, read_treebank); the two may
be different sentences.  The settings of training are the dataclasses of
config.py (a configuration file, or given to the functions).

    from enju.core import (Analyzer, ForestsConfig, make_forests, read_tagged, read_treebank,
                           train_forest_model, train_supertagger)

    train_supertagger(read_tagged("tagged-train.jsonl"), read_tagged("tagged-dev.jsonl"), "tagger")
    make_forests("grammar.toml", "tagger", read_treebank("treebank-train.jsonl"), "train.pt")
    make_forests("grammar.toml", "tagger", read_treebank("treebank-dev.jsonl"), "dev.pt",
                 ForestsConfig(beta=0.01, add_gold=False))
    train_forest_model(["train.pt"], ["dev.pt"], "model", grammar="grammar.toml")

    a = Analyzer("model", "tagger")
    for r in a.analyze([["Dogs", "bark"]]):   # sentences of words
        r.status, r.parses[0].score, r.parses[0].tree, r.parses[0].sign

A word given to `Analyzer.analyze` is its surface form, or a dict of its
properties: `surface` and any others, e.g. those named in `[semantics]
lexical` of the grammar (`{"surface": "Dogs", "lemma": "dog"}`).  The
models see only the surface forms, as they are.  The signs are
`enju_parser.FeatureStructure`s of a workspace (`enju_parser.Workspace`) over
the grammar's types.

The Enju parser of running text (pipeline.py) is built on this: its
`EnjuPipeline` loads the models with an `Analyzer` and parses with it.
"""

import dataclasses
import math
import numbers
import os
import threading
from dataclasses import dataclass, field
from pathlib import Path

import enju_parser
import numpy as np
import torch

from . import forest_model, tagger_train
from .config import ForestModelConfig, ForestsConfig, SupertaggerConfig, make
from .data import (  # noqa: F401
    TaggedSentence,
    TreebankSentence,
    length_batches,
    read_tagged,
    read_treebank,
    tree_leaves,
    write_tagged,
    write_treebank,
)
from .forest_model import KINDS, ForestModel, forest_from_bytes, forest_scores
from .model import Supertagger, default_device, labels_digest, within_beam

# ---------------------------------------------------------------------------
# Training


def _config(cls, config, overrides: dict):
    """The settings: `config` (an instance of `cls`, default the defaults)
    with `overrides` (e.g. epochs=5)."""
    if config is not None and not isinstance(config, cls):
        raise ValueError(f"the settings are not a {cls.__name__}: {config!r}")
    base = config if config is not None else cls()
    return make(cls, dataclasses.asdict(base), overrides) if overrides else base


def train_supertagger(train: list[TaggedSentence], dev: list[TaggedSentence], out: str | Path,
                      config: SupertaggerConfig | None = None, device=None, **overrides) -> Supertagger:
    """Trains a supertagger: a pretrained encoder (`config.encoder`, a name
    or directory of a model of Hugging Face transformers) and a classifier
    over the templates of `train`, saved in `out` (the model of the best
    accuracy on `dev`; that of each epoch N in `out/epoch-N`) and returned.
    `config` (default SupertaggerConfig()) with `overrides` (e.g.
    epochs=5).  The supertagger sees the surface forms of the words."""
    c = _config(SupertaggerConfig, config, overrides)
    train, dev = ([TaggedSentence([_surface(w) for w in s.words], s.templates, s.extra) for s in d]
                  for d in (train, dev))
    return tagger_train.train_supertagger(train, dev, Path(out), c, device)


def make_forests(grammar: str | Path, tagger: str | Path, sentences: list[TreebankSentence], out: str | Path,
                 config: ForestsConfig | None = None, device=None, **overrides) -> list[dict]:
    """The training data of the disambiguation model: each sentence parsed
    with the lexical entries of the supertagger saved in `tagger` within the
    beam `config.beta` (and with `config.add_gold` its gold entries), its
    forest with the gold derivation marked (if it is in the forest), saved
    with the supertagger's word vectors and its candidates of each word in
    `out` (the input of `train_forest_model`) and returned.  `grammar`: its grammar.toml, with
    the templates of the supertagger's labels.  `config` (default
    ForestsConfig()) with `overrides`.  The forests are kept in memory: a
    large treebank goes in pieces (e.g. of a few thousand sentences).  A
    sentence longer than the encoder's input has no forest."""
    c = _config(ForestsConfig, config, overrides)
    device = torch.device(device) if device is not None else default_device()
    out = Path(out)
    if not sentences:
        raise ValueError("no sentences")
    gold_templates = {t for s in sentences for t in tree_leaves(s.tree)}  # (trees checked by TreebankSentence)
    model = Supertagger.load(Path(tagger)).to(device).eval()
    g = grammar if isinstance(grammar, enju_parser.Grammar) else enju_parser.Grammar(str(grammar))
    templates = set(g.template_names())
    unknown = sum(label not in templates for label in model.labels)
    if unknown * 2 > len(model.labels):
        raise ValueError(f"{tagger}: {unknown} of the supertagger's {len(model.labels)} labels are not templates "
                         f"of the grammar {grammar}")
    if unknown:
        print(f"{unknown} of the supertagger's {len(model.labels)} labels are not templates of the grammar",
              flush=True)
    if gold_templates - templates:
        names = gold_templates - templates
        n = sum(not templates.issuperset(tree_leaves(s.tree)) for s in sentences)
        print(f"{n} gold derivations with lexical entries that are not templates of the grammar "
              f"({', '.join(sorted(names)[:5])}{', ...' if len(names) > 5 else ''})", flush=True)
    parser = enju_parser.Parser(g, **c.parse_options())
    surfaces = [[_surface(w) for w in s.words] for s in sentences]
    fits = model.fits(surfaces)
    fit = [i for i, ok in enumerate(fits) if ok]
    if len(fit) < len(sentences):
        print(f"{len(sentences) - len(fit)} sentences without forests, too long for the encoder "
              f"({model.max_subwords} subwords)", flush=True)
    # one run of the encoder: the scores of the lexical entries and the word vectors
    logps, vectors = forest_model.tagged_vectors(model, [surfaces[i] for i in fit], device, c.batch_size)
    logps, vectors = dict(zip(fit, logps)), dict(zip(fit, vectors))
    label_index = {l: i for i, l in enumerate(model.labels)}
    data, parsed, found = [], 0, 0
    for i, s in enumerate(sentences):
        if i not in logps:
            data.append({"words": surfaces[i], "candidates": [[] for _ in s.words]})
            continue
        # the lexical entries within the beam, the best first
        candidates = []
        for row in logps[i]:
            ids = torch.nonzero(within_beam(row, c.beta)).flatten().tolist()
            kept = sorted(((float(row[j]), model.labels[j]) for j in ids), reverse=True)
            candidates.append([name for _, name in kept])
        status, d, _ = parser.parse(s.words, candidates, gold=s.tree, add_gold=c.add_gold)
        if d is None:
            d = {"status": status, "words": surfaces[i]}
        else:
            parsed += 1
            found += d["gold"] is not None
        f = forest_model.as_arrays(d, label_index)  # (the forest's lists are large)
        f["candidates"] = candidates  # of the supertagger, the best first (for analyses)
        data.append(f)
    print(f"{len(sentences)} sentences: {parsed} parsed, the gold derivation in the forest of {found}",
          flush=True)
    hidden = model.encoder.config.hidden_size
    for i, f in enumerate(data):  # (no vectors of the words of a sentence too long for the encoder)
        f["vectors"] = vectors[i] if i in vectors else np.zeros((len(f["words"]), hidden), dtype=np.float16)
    forest_model.save_prepared(out, Path(tagger), data, model.labels, dataclasses.asdict(c))
    return data


def train_forest_model(train: list[str | Path], dev: list[str | Path], out: str | Path,
                       config: ForestModelConfig | None = None, grammar: str | Path | None = None, device=None,
                       **overrides) -> ForestModel:
    """Trains the disambiguation model on the forests of the files `train`
    (made by `make_forests`), with the development data `dev`; saved in
    `out` (with `grammar`, the grammar.toml of the forests, copied into
    `out/grammar`) and returned.  `config` (default ForestModelConfig())
    with `overrides` (e.g. epochs=5, finetune=True)."""
    return forest_model.train([Path(p) for p in train], [Path(p) for p in dev], Path(out),
                              _config(ForestModelConfig, config, overrides),
                              Path(grammar) if grammar is not None else None, device)


# ---------------------------------------------------------------------------
# Analysis


@dataclass(frozen=True)
class Options:
    """Settings of the analysis (`Analyzer`): separate from those of the
    grammar (grammar.toml) and of the model (fixed by training), and fixed
    once made.  The defaults are here only: the parser (enju_parser.Parser)
    has none of its own.  (The Enju pipeline has more: pipeline.EnjuOptions.)"""
    # Widths of the beam of lexical entries, tried from the narrowest.
    betas: tuple[float, ...] = (0.01, 0.001, 0.0001)
    # Derivations tried when the semantics cannot be built.
    max_tries: int = 10
    # The limits of parsing a sentence, which stop the rare sentence whose
    # chart grows abnormally (the charts of parsed sentences are several
    # times smaller).
    max_sentence_length: int = 200  # words
    max_edges: int = 50_000  # edges of the chart
    max_memory: float = 2.0  # GiB of the parser's store (under 16)
    max_time: float | None = None  # seconds of parsing a sentence (None: no limit)
    # words of a phrase that neither starts nor ends the sentence (None: no limit)
    max_constituent_length: int | None = None
    # The beam of each cell of the chart, by the inside scores of edges (the
    # best sum of the supertagger's log p of their lexical entries): edges at
    # least as good as the `cell_beam_edges`-th best of the cell (ties kept)
    # and at most `cell_beam_width` below the best one; None: no such limit.
    cell_beam_edges: int | None = 8
    cell_beam_width: float | None = None
    fragments: bool = True  # fragmental parses of sentences without a parse
    fragment_penalty: float = 2.0  # cost of each fragment (in scores of the model)
    nbest: int = 1
    # The encoder in bfloat16 (the classifiers stay in float32); None: on a
    # GPU (faster, the same accuracy), not on the CPU (slower).
    bf16: bool | None = None

    def __post_init__(self):
        if isinstance(self.betas, list):
            object.__setattr__(self, "betas", tuple(self.betas))

    def check(self):
        """A ValueError if a setting is out of its range (TypeError if not
        of its type)."""
        if not isinstance(self.betas, (tuple, list)) or not self.betas:
            raise ValueError("Options.betas: not a nonempty sequence of beams")
        for b in self.betas:
            _check_number("betas", b, float, lambda x: 0 <= x <= 1, "from 0 to 1")
        _check_number("max_tries", self.max_tries, int, lambda x: x > 0, "> 0")
        _check_number("max_sentence_length", self.max_sentence_length, int, lambda x: x > 0, "> 0")
        _check_number("max_edges", self.max_edges, int, lambda x: x > 0, "> 0")
        _check_number("max_memory", self.max_memory, float, lambda x: 0 < x < 16, "over 0 and under 16")
        _check_number("max_time", self.max_time, float, lambda x: x > 0, "> 0", optional=True)
        _check_number("max_constituent_length", self.max_constituent_length, int, lambda x: x > 0, "> 0",
                      optional=True)
        _check_number("cell_beam_edges", self.cell_beam_edges, int, lambda x: x > 0, "> 0", optional=True)
        _check_number("cell_beam_width", self.cell_beam_width, float, lambda x: x >= 0, ">= 0", optional=True)
        _check_number("fragment_penalty", self.fragment_penalty, float, lambda x: 0 <= x <= 1e6,
                      "from 0 to 1e6")
        _check_number("nbest", self.nbest, int, lambda x: x > 0, "> 0")
        for name in ("fragments",) + (() if self.bf16 is None else ("bf16",)):
            if not isinstance(getattr(self, name), bool):
                raise TypeError(f"Options.{name}: not a bool")

    def parse_options(self) -> dict:
        """The settings of parsing, as arguments of enju_parser.Parser."""
        return {"max_sentence_length": self.max_sentence_length, "max_edges": self.max_edges,
                "max_memory": int(self.max_memory * 2**30), "max_seconds": self.max_time,
                "max_constituent_length": self.max_constituent_length,
                "cell_beam_edges": self.cell_beam_edges, "cell_beam_width": self.cell_beam_width}


@dataclass
class Node:
    """A node of a derivation: a rule application or a word's lexical entry
    (`lexical`), over the words `start`..`end`, with its sign."""
    name: str  # the rule's, or the template's
    lexical: bool
    start: int
    end: int
    sign: "enju_parser.FeatureStructure"


@dataclass
class Derivation:
    """A derivation over the words `start`..`end` (all of a sentence, or a
    fragment): its tree `(rule daughter ...)`, the root's sign and its nodes
    in pre-order (the root first)."""
    tree: str
    start: int
    end: int
    sign: "enju_parser.FeatureStructure"
    nodes: list[Node]


@dataclass
class Analysis:
    """A parse: its score by the model and its derivation (several, left to
    right, for a fragmental parse)."""
    score: float
    derivations: list[Derivation]

    @property
    def tree(self) -> str:
        """The derivation tree (of a parse that is not fragmental)."""
        return self._whole().tree

    @property
    def sign(self) -> "enju_parser.FeatureStructure":
        """The root's sign (of a parse that is not fragmental)."""
        return self._whole().sign

    @property
    def nodes(self) -> list[Node]:
        """The nodes (of a parse that is not fragmental)."""
        return self._whole().nodes

    def _whole(self) -> Derivation:
        if len(self.derivations) != 1:
            raise ValueError(f"a fragmental parse of {len(self.derivations)} derivations")
        return self.derivations[0]


@dataclass
class AnalyzedSentence:
    """The analysis of a sentence: its words (as given), status
    (enju_parser.SUCCESS, FRAGMENTAL, or why it has no parse) and parses
    (the best first; none without a parse)."""
    words: list
    status: str
    parses: list[Analysis] = field(default_factory=list)
    retries: int = 0  # derivations tried before, whose semantics failed


class Analyzer:
    """The models (the disambiguation model, its supertagger and grammar) and
    the analysis of sentences of words: the supertagger's lexical entries,
    parsing with the narrowest beam that gives a parse, the model's scores of
    the forest, and the best derivations whose semantics can be built."""

    def __init__(self, model: str | Path, tagger: str | Path | None = None,
                 grammar: "str | Path | enju_parser.Grammar | None" = None, device=None,
                 options: Options | None = None):
        """`model`: the disambiguation model's directory; `tagger`: the
        supertagger's (default: the model's own, of a model trained with
        `finetune`); `grammar`: its grammar.toml or the grammar loaded
        (default: the model's, see `model_grammar`).  `device`: a
        torch.device or its name (default: a GPU if there is one)."""
        self.device = torch.device(device) if device is not None else default_device()
        options = options if options is not None else Options()
        if not isinstance(options, Options):
            raise TypeError(f"options: {type(options).__name__}, not Options")
        options.check()
        self.options = options
        self.betas = sorted(options.betas, reverse=True)
        self.model = ForestModel.load(Path(model)).to(self.device).eval()
        # A model with a trained encoder has its own supertagger (in MODEL/tagger).
        if self.model.tagger is not None:
            self.tagger = self.model.tagger
            self.tagger_path = Path(model) / "tagger"  # the supertagger's directory
        elif tagger is None:
            raise ValueError("the model has no supertagger of its own: give one")
        else:
            self.tagger = Supertagger.load(Path(tagger)).to(self.device).eval()
            self.tagger_path = Path(tagger)
            # the model scores the labels of the supertagger it was trained with
            digest = self.model.labels_digest
            if (len(self.tagger.labels) != self.model.head.out_features
                    or digest is not None and labels_digest(self.tagger.labels) != digest):
                raise ValueError(f"{tagger}: not the supertagger of the model (other labels)")
        bf16 = options.bf16 if options.bf16 is not None else self.device.type in ("cuda", "mps")
        if bf16:
            self.tagger.encoder.to(torch.bfloat16)
        if grammar is None:
            grammar = model_grammar(model)
        if isinstance(grammar, (str, os.PathLike)):
            grammar = enju_parser.Grammar(str(grammar))
        elif not isinstance(grammar, enju_parser.Grammar):
            raise TypeError(f"grammar: {type(grammar).__name__}, not a path or an enju_parser.Grammar")
        if not set(self.tagger.labels) & set(grammar.template_names()):
            raise ValueError("no label of the supertagger is a template of the grammar: "
                             "not the grammar of the models")
        self.grammar = grammar
        # the supertagger's labels and the model's vocabulary, for parse_tagged
        self.forest_vocab = enju_parser.ForestVocab(self.grammar, self.tagger.labels, self.model.vocab.rules,
                                                    self.model.vocab.cat_values)
        self.parser = self.new_parser()
        self._local = threading.local()  # the parser of each thread calling analyze

    def thread_parser(self) -> "enju_parser.Parser":
        """The parser of the calling thread."""
        parser = getattr(self._local, "parser", None)
        if parser is None:
            parser = self._local.parser = self.new_parser()
        return parser

    def new_parser(self) -> "enju_parser.Parser":
        """A parser of the grammar with the options' limits (one per thread)."""
        return enju_parser.Parser(self.grammar, **self.options.parse_options())

    def parse_tagged(self, parser: "enju_parser.Parser", words: list, vector: torch.Tensor,
                     logp: torch.Tensor) -> tuple:
        """A sentence tagged (`vector` and `logp` of Supertagger.tag) parsed
        with the narrowest beam that gives a parse (see
        enju_parser.Parser.parse_tagged; without the GIL): (status, the
        forest as arrays for the model or None, the parsed sentence or None,
        the number of wider beams tried)."""
        status, arrays, p, widened = parser.parse_tagged(
            words, np.ascontiguousarray(logp.numpy(), dtype=np.float32), self.betas, self.forest_vocab,
            self.options.fragments)
        f = None
        if p is not None:
            f = forest_from_bytes(arrays)
            f["words"], f["vectors"] = [_surface(w) for w in words], vector.half().numpy()
        return status, f, p, widened

    def unparsed_status(self, words: int) -> str:
        """The status of a sentence of `words` words not tagged, being too
        long for the supertagger: that of the parser's limit on words, if it
        is over it."""
        limit = self.options.max_sentence_length
        return enju_parser.TOO_LONG if words > limit else enju_parser.TEXT_TOO_LONG

    @torch.no_grad()
    def analyze(self, sentences: list[list], workspace: "enju_parser.Workspace | None" = None,
                batch_size: int = 32, nbest: int | None = None) -> list[AnalyzedSentence]:
        """The analyses of sentences of words (each its surface form or a
        dict of its properties, see the module's documentation), with their
        signs in `workspace` (default: a new one over the grammar);
        `nbest`, if given, replaces that of the options."""
        if batch_size < 1:
            raise ValueError(f"batch_size {batch_size} is not positive")
        o = self.options
        nbest = o.nbest if nbest is None else nbest
        _check_number("nbest", nbest, int, lambda x: x > 0, "> 0")
        parser = self.thread_parser()
        ws = workspace if workspace is not None else enju_parser.Workspace(self.grammar)
        if isinstance(sentences, str) or any(isinstance(s, (str, dict)) for s in sentences):
            raise TypeError("sentences: a list of sentences, each a list of words")
        surfaces = [[_surface(w) for w in s] for s in sentences]
        for i, s in enumerate(surfaces):
            if "" in s:
                raise ValueError(f"sentence {i}: word {s.index('')} is empty")
        tagged = {}
        limit = o.max_sentence_length  # sentences over it are not parsed
        for idx in length_batches((i for i, s in enumerate(surfaces) if 0 < len(s) <= limit),
                                  lambda i: len(surfaces[i]), batch_size):
            results = self.tagger.tag([surfaces[i] for i in idx], self.device)
            tagged.update(zip(idx, results))
        out = []
        for k in range(0, len(sentences), batch_size):
            batch = range(k, min(k + batch_size, len(sentences)))
            parsed = {}
            for i in batch:
                if not sentences[i]:
                    parsed[i] = (enju_parser.EMPTY_LINE, None, None)
                elif tagged.get(i) is None:
                    parsed[i] = (self.unparsed_status(len(sentences[i])), None, None)
                else:
                    vector, logp, _ = tagged[i]
                    try:
                        status, f, p, _ = self.parse_tagged(parser, list(sentences[i]), vector, logp)
                    except (ValueError, RuntimeError) as e:
                        raise type(e)(f"sentence {i}: {e}") from None
                    parsed[i] = (status, f, p)
            forests = [(i, f) for i, (_, f, _) in parsed.items() if f is not None]
            scores = {}
            if forests:
                for (i, _), s in zip(forests, forest_scores(self.model, [f for _, f in forests], self.device)):
                    scores[i] = [s[kind].tolist() for kind in KINDS]
            for i in batch:
                status, _, p = parsed[i]
                if p is None:
                    out.append(AnalyzedSentence(list(sentences[i]), status))
                    continue
                status, parses, retries = parser.analyze(
                    p, *scores[i], ws, o.max_tries, o.fragments, o.fragment_penalty, nbest)
                out.append(AnalyzedSentence(list(sentences[i]), status, [_analysis(a) for a in parses], retries))
        return out


def _check_number(name: str, x, kind: type, ok, what: str, optional: bool = False):
    """Checks a setting: a number of `kind` (an int for a float too; not a
    bool) for which `ok` holds (or None if `optional`)."""
    if x is None and optional:
        return
    kinds = numbers.Real if kind is float else numbers.Integral
    if isinstance(x, bool) or not isinstance(x, kinds):
        raise TypeError(f"Options.{name}: {x!r} is not {'a number' if kind is float else 'an int'}")
    if math.isnan(x) or not ok(x) or kind is int and x >= 2**63:
        raise ValueError(f"Options.{name}: {x!r} is not a number {what}")


def model_grammar(model: str | Path) -> Path:
    """The grammar.toml of the grammar saved with a model,
    MODEL/grammar/grammar.toml."""
    grammar = Path(model) / "grammar/grammar.toml"
    if not grammar.exists():
        raise ValueError(f"{model} has no grammar ({grammar}): give one")
    return grammar


def _surface(word) -> str:
    """The surface form of an input word (a string or a dict of its properties)."""
    if isinstance(word, str):
        return word
    if isinstance(word, dict) and isinstance(word.get("surface"), str):
        return word["surface"]
    raise ValueError(f"not a word: {word!r} (a string, or a dict with a string `surface`)")


def _analysis(d: dict) -> Analysis:
    return Analysis(d["score"], [
        Derivation(t["tree"], t["start"], t["end"], t["sign"], [Node(**n) for n in t["nodes"]])
        for t in d["trees"]])
