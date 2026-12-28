# Using Enju from Python

Enju can be used from Python in three layers:

- the package `enju`: the whole pipeline of the Enju grammar (text in,
  parses out), as the `enju parse` command (`EnjuPipeline`);
- the module `enju.core`: training the models for another grammar of the
  parser's format, and parsing word sequences with them into derivations
  and their signs ([below](#other-grammars-enjucore));
- the module `enju_parser`: the parser itself (Rust), and typed feature
  structures of the grammar, for working with the signs or the grammar.

All three are in the environment of `python/` (`uv sync`; see the
[README](../README.md)).  Below, `MODEL` is the directory of a model.

## The pipeline of the Enju grammar (`enju`)

```python
from enju import EnjuOptions, EnjuPipeline

with EnjuPipeline("MODEL") as p:
    for r in p.parse_text("John has a dog that barks. It runs."):
        print(r.status, r.text, [(w.surface, w.base, w.pos) for w in r.words])
        best = r.parses[0]
        print(best.score, best.dep)
    p.parse_tokens([["John", "runs", "."]])
```

`EnjuPipeline(model, tagger=None, grammar=None, device=None, options=None)` loads a model.
The grammar defaults to the model's own (`MODEL/grammar`).  A model trained
with `train-forest --finetune` (as the released ones) has its own
supertagger (`MODEL/tagger`), which is used; another needs one (`tagger`).
`device` is `"cuda"`, `"mps"`, `"cpu"` (default: a GPU if
there is one).  Close it (or use it in a `with` statement) to stop its
threads.

| method | |
|---|---|
| `parse_text(text, one_per_line=False, batch_size=32, max_sentences=None, nbest=None, signs=None)` | parses running text (split into sentences, or a sentence per line) |
| `parse_tokens(sents, ...)` | parses tokenized sentences (lists of words in the Penn Treebank style), the words as they are (empty ones left out, and the sentence-final period, ? or ! not given to the parser, as for text; an empty list gives an `empty line`; control characters replaced as in `enju parse`, and lone surrogates as U+FFFD) |
| `parse_signs(text, workspace, ...)` | as `parse_text`, with the signs of the phrases copied into a `Workspace` (below) |

`EnjuOptions` has the settings of `enju parse` (the defaults are the same; those of the
analysis are `enju.core.Options`, which it extends):

| field | `enju parse` |
|---|---|
| `betas=(0.01, 0.001, 0.0001)` | `--beta` |
| `max_tries=10` | `--max-tries` |
| `max_sentence_length=200`, `max_edges=50_000`, `max_memory=2.0`, `max_time=None`, `max_constituent_length=None` | `-W`, `-E`, `--max-memory`, `--max-time`, `-C` |
| `cell_beam_edges=8`, `cell_beam_width=None` | `--cell-beam-edges`, `--cell-beam-width` |
| `fragments=True`, `fragment_penalty=2.0` | `--no-fragments`, `--fragment-penalty` |
| `nbest=1`, `signs=False` | `-N`, `--format sign` |
| `bf16=None`, `sort_window=1024`, `threads=2` | `--bf16`, `--sort-window`, `--threads` |

Each sentence gives an `EnjuResult`:

| field | |
|---|---|
| `text`, `start`, `end` | the sentence and its character offsets in the input |
| `words` | the words given to the parser: `EnjuWord(surface, base, pos, start, end)` |
| `status` | the parse status: `enju_parser.SUCCESS` (`"success"`), `FRAGMENTAL`, or why there is no parse ([output-formats.md](output-formats.md#10-the-sentence-element-and-the-parse-status)) |
| `parses` | the parses, the best first (one if the sentence was not parsed) |

and each parse an `EnjuParse`:

| field | |
|---|---|
| `xml`, `so`, `dep`, `json` | the output in each format ([output-formats.md](output-formats.md)) |
| `sign` | the signs in JSON (with `signs=True`), else None |
| `score` | the score of the derivation (the log-linear model's) |
| `relations` | the predicate-argument relations of each tree (one, or one per fragment): `{"head": word, "pas": [(word, predicate, [(label, word)])]}`, the words by their positions (None for an unknown argument) |
| `sign_nodes` | with `parse_signs`, the sign of each phrase (a `FeatureStructure`) by its id (`c0`, ... as in `xml`) |

The ids of sentences, phrases and words (`s0`, `c0`, `t0`) are numbered
through all the outputs of a pipeline, as in an output file.

## Other grammars (`enju.core`)

The supertagger and the disambiguation model do not depend on the Enju
grammar: they can be trained for any grammar of the parser's format
([grammar-format.md](grammar-format.md)) that has `[parse]` and
`[semantics]` in its `grammar.toml` (not the `[output]` of the Enju
grammar), and the parser then gives the derivations of word sequences and
their signs.  Turning text into words, and signs into an output, is left to
the program.  `python/tests/test_core.py` does all this with a small
grammar (`python/tests/data/toy`).

```python
from enju.config import ForestsConfig, SupertaggerConfig
from enju.core import (Analyzer, Options, make_forests, read_tagged, read_treebank,
                       train_forest_model, train_supertagger)

# 1. the supertagger: the words of sentences and their gold lexical entries
train_supertagger(read_tagged("tagged-train.jsonl"), read_tagged("tagged-dev.jsonl"), "tagger",
                  SupertaggerConfig(encoder="roberta-base", epochs=3))
# 2. forests of the sentences with their gold derivations (a wide beam and the
#    gold entries for training; the beam of parsing for development)
make_forests("grammar.toml", "tagger", read_treebank("treebank-train.jsonl"), "train.pt")
make_forests("grammar.toml", "tagger", read_treebank("treebank-dev.jsonl"), "dev.pt",
             ForestsConfig(beta=0.01, add_gold=False))
# 3. the disambiguation model (with the grammar, copied into model/grammar)
train_forest_model(["train.pt"], ["dev.pt"], "model", grammar="grammar.toml", epochs=10)

a = Analyzer("model", "tagger", options=Options(nbest=3))
for r in a.analyze([[{"surface": "Dogs", "lemma": "dog"}, {"surface": "bark", "lemma": "bark"}]]):
    print(r.status)                          # enju_parser.SUCCESS, FRAGMENTAL, or why not parsed
    for p in r.parses:                       # the best first
        print(p.score, p.tree)               # (subj_head "N" "V_intrans")
        p.sign                               # the root's sign, a FeatureStructure
        [(n.name, n.start, n.end, n.sign) for n in p.nodes]
```

The training data is two sets of sentences, which may differ: for the
supertagger, the words and their gold lexical entries (template names);
for the disambiguation model, the words and their gold derivations (a
treebank).  As files, each is JSON lines, a sentence per line (read by
`read_tagged` and `read_treebank`, written by `write_tagged` and
`write_treebank`; other keys of a line are kept in `extra`):

```json
{"words": ["Dogs", "bark"], "templates": ["N", "V_intrans"]}
{"words": ["Dogs", "bark"], "tree": "(subj_head \"N\" \"V_intrans\")"}
```

A derivation is `(rule daughter ...)` with the words' lexical entries as
quoted template names.  A template `UNK` in the supertagger's data (an
entry that is none of the grammar's) is not learned.  A word is a string or
a dict with its `surface` (as for `analyze`, below); the models see only
the words' surface forms, as they are.  The files are checked as they are
read (a `ValueError` naming the file and line).  A sentence longer than the
encoder's input is left out of training (with a forest file, it has no
forest).

The settings of training are the dataclasses of `enju/config.py`, with their
defaults: `SupertaggerConfig` (the encoder, epochs, learning rates, weight
decay, warmup, dropout, the encoder's input length ...), `ForestsConfig`
(the beam, the gold entries, the parser's limits) and `ForestModelConfig`.
Each function takes one (default: the defaults) and keyword arguments that
override it (`epochs=5`); `config.load_config(path)` reads a configuration
file (TOML, a table for each: `[supertagger]`, `[forests]`,
`[forest_model]`, and `[pos]` of `enju train-pos`), and
`config.make(SupertaggerConfig, table)` makes one of a table.  The settings
are checked when a dataclass is made (a `ValueError` for a wrong type or a
value out of range).  The settings used are saved with the model
(`train_config.json`; with the forests, in their file).  A file of forests
names the supertagger that made them (and the digest of its labels): the
forests of training and development are of the labels of the model's
supertagger.

| function | |
|---|---|
| `train_supertagger(train, dev, out, config=None, device=None, **overrides)` | the supertagger (`TaggedSentence`s), saved in `out` |
| `make_forests(grammar, tagger, sentences, out, config=None, device=None, **overrides)` | the forests of `TreebankSentence`s with the gold derivations marked, with the supertagger's word vectors and candidates, saved in `out` (a large treebank in pieces of a few thousand sentences) |
| `train_forest_model(train, dev, out, config=None, grammar=None, device=None, **overrides)` | the disambiguation model, saved in `out` (the model of each epoch N in `out/epoch-N`) |
| `Analyzer(model, tagger=None, grammar=None, device=None, options=None)` | the models; the supertagger and the grammar (its `grammar.toml`, or a `Grammar` loaded) default to the model's own (`MODEL/tagger`, `MODEL/grammar`) |
| `Analyzer.analyze(sentences, workspace=None, batch_size=32, nbest=None)` | the `AnalyzedSentence`s of sentences of words, with the signs in `workspace` (default: a new one over the grammar) |

A word given to `analyze` is its surface form, or a dict of its properties:
`surface` and any others, e.g. those that `[semantics] lexical` of the
grammar names (as `{lemma}`; see
[grammar-format.md](grammar-format.md#configuration-grammartoml)).  A word
without a property that the grammar names is an error (`RuntimeError`).
`Options` are the settings of the analysis: the beam (`betas`), the
parser's limits, `max_tries`, `fragments`, `fragment_penalty`, `nbest` and
`bf16`; they are checked when the models are loaded (a `ValueError` for a
value out of the range that `enju parse` allows, a `TypeError` for one of
another type); they cannot be changed
(a frozen dataclass: make new ones with `dataclasses.replace`).  An `Analyzer` can be used by several
threads at once (each parses with a parser of its own).  A sentence is a list of
words, not a string, and a word's surface form is not empty.

| class | fields |
|---|---|
| `AnalyzedSentence` | `words`, `status`, `parses` (the best first; none if not parsed), `retries` |
| `Analysis` (a parse) | `score`, `derivations` (one; several, left to right, for a fragmental parse); `tree`, `sign` and `nodes` of a parse that is not fragmental |
| `Derivation` | `tree`, `start`, `end` (its words), `sign` (the root's), `nodes` (in pre-order, the root first) |
| `Node` | `name` (the rule's, or the template's for a word), `lexical`, `start`, `end`, `sign` |

The pipeline of the Enju grammar is built on this layer: `EnjuPipeline`
loads the models with an `Analyzer` (`p.analyzer`), and gives the parser
the words with their properties `base` and `pos`, which the Enju output
(`enju_parser.enju.EnjuOutput`) writes.

## The parser and feature structures (`enju_parser`)

`enju_parser` is the Python module of the Rust parser.  Most programs need
only the pipeline; this module is for reading or building feature
structures of the grammar (the signs of a parse, the lexical templates, the
grammar's types), as the grammar development tools (`enju3-devel`) do.

```python
import enju_parser

g = enju_parser.Grammar("MODEL/grammar/grammar.toml")
ts = g.type_system
ts.is_subtype("hpsg_verb", "hpsg_head")      # True
ts.features("hpsg_valence")                  # [("SUBJ", "synsem_opt"), ("COMPS", "list(hpsg_synsem_base)"), ...]

ws = enju_parser.Workspace(g)
t = ws.template("[D<N.3sg>]")                # a copy of a lexical template
t.get(r"SYNSEM\LOCAL\CAT\HEAD").type         # "hpsg_noun"
s = ws.fs(r"SYNSEM\LOCAL\CAT\(HEAD\hpsg_verb & VAL\SUBJ\none)")
with ws.attempt() as a:                      # undone if the block fails or raises
    if not s.unify(t):
        a.fail()

from enju_parser.enju import enju_base_form
enju_base_form("ran", "VBD")                 # "run" (the base forms of the Enju pipeline)
```

The signs of a parse:

```python
from enju import EnjuPipeline

with EnjuPipeline("MODEL") as p:
    ws = enju_parser.Workspace(p.grammar)
    r = p.parse_signs("John runs.", ws)[0]
    for id, sign in r.parses[0].sign_nodes.items():
        print(id, sign.get(r"SYNSEM\LOCAL\CAT\HEAD").type)
```

| class | |
|---|---|
| `Grammar(path, templates=None)` | a grammar (`grammar.toml`); `type_system`, `template_names()` |
| `TypeSystem` | the type hierarchy: `is_subtype`, `parents`, `children`, `subtypes`, `glb`, `features`, `introducer`, `types` |
| `Workspace(grammar)` or `Workspace(type_system)` | a mutable workspace of feature structures: `new(type)`, `fs(description, vars)`, `template(name)`, `mark()`, `undo(mark)`, `attempt()`; the grammar's rules (`apply_rule`, `apply_root`, `explain_rule`, `load_rules`) |
| `FeatureStructure` | a node of a workspace: `type`, `value`, `get(path)`, `lookup(path)`, `features()`, `list_items()`, `unify(other)`, `unify_path(path, value)`, `unifiable`, `explain_unify`, `overwrite`, `restrict`, `generalize`, `copy()`, `equivalent(other)`, `str(fs)` |
| `Parser(grammar, ...)` | the parser, as the pipeline uses it (see below) |

The Enju grammar's own parts are in `enju_parser.enju`: `EnjuGrammar(path,
templates=None)` (a `Grammar` with the output of its `[output]`),
`EnjuOutput(grammar)` (the output of an `EnjuGrammar`: XML, stand-off,
predicate-argument relations; `write(parser, parsed, ...)` of a parsed
sentence, `write_failure` of one not parsed, and the status `XML_ERROR`)
and `enju_base_form(word, pos)`.

Paths and descriptions are written as in the grammar files
([grammar-format.md](grammar-format.md)): `SYNSEM\LOCAL\CAT\HEAD`,
`hpsg_verb & VAL\SUBJ\none`, with `$X` for a variable given in `vars`.  A
unification that fails returns False and changes nothing.  `a == b` is
true when `a` and `b` are the same node (after `a.unify(b)`, they are);
feature structures are not hashable (key a dict by `fs.handle`).

`Parser` parses words with given candidate lexical entries into a forest
(`parse`, with the gold derivation marked for training data, or
`parse_tagged` with the supertagger's scores), and gives the derivations
chosen with the scores of the forest's links with their signs (`analyze`,
for any grammar); `EnjuOutput.write` gives the output of the Enju grammar
from them.  `python/enju/core.py` and `python/enju/pipeline.py` show how.
The interface is documented in `crates/enju-py/src/lib.rs` and
`crates/enju-py/src/enju.rs`, and the methods
of all the classes by their docstrings (`help(enju_parser.Workspace)`).
