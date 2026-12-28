"""Parsing running text with the Enju grammar: the whole pipeline (built on
core.Analyzer, with the input and output of the Enju grammar).

text -> sentences and words (preprocess.py; the Penn Treebank's quote
tokens given to the encoder as the character, enju_encoder_word) ->
the supertagger: candidate lexical entries within the beam, and POS tags
(pos.EnjuPosClassifier, on the supertagger's vectors) -> base forms (the
words' properties `base` and `pos`, for the output) -> the parser (Rust,
enju_parser): forest -> the disambiguation model: link scores -> the
parser: the best derivation whose semantics can be built -> the output of
the Enju grammar (enju_parser.enju.EnjuOutput): XML, stand-off, etc.

The beam is given by a list of widths (betas), from the narrowest: a sentence
that has no parse with the lexical entries within one beam is parsed again
with the next, wider one.  A sentence over a limit of the parser (length,
edges, memory) is not, as a wider beam only makes it worse.
A sentence of more words than the parser's limit has the status of that
limit (TOO_LONG); one of fewer words, but too long for the supertagger's
input (its max_subwords subwords), is not parsed either: its status is
TEXT_TOO_LONG.

A sentence still without a parse (no parse with the widest beam, or over the
edge or memory limit), or whose derivations all fail in semantics, gets a
fragmental parse: the sequence of edges covering it with the best sum of
scores, each fragment costing `fragment_penalty`.

Python interface:

    p = EnjuPipeline(model, tagger, grammar, device, EnjuOptions(...))
    for r in p.parse_text("John runs. Mary walks."):    # running text
        print(r.status, r.words, r.parses[0].dep)
    p.parse_tokens([["John", "runs", "."]])             # tokenized sentences
    ws = enju_parser.Workspace(p.grammar)               # the signs as feature structures
    r = p.parse_signs("John runs.", ws)
    sign = r[0].parses[0].sign_nodes["c0"]              # a FeatureStructure (enju_parser)

Each result (`EnjuResult`) has its sentence, words, parse status and parses:
one, or with `nbest` > 1 up to that many (the best first); a fragmental
parse is one parse of several trees.  A parse (`EnjuParse`) has its score, the
outputs `xml`, `so` (stand-off), `json` (the XML as JSON) and `dep`
(predicate-argument relations, as `enju -d`), `sign` (the signs in JSON, with `EnjuOptions(signs=True)`; else None) and
`relations` (see enju_parser.enju).

The command line (`enju parse`, cli.py) reads the whole input, or
processes it as it comes (--stream).
Offsets in the stand-off format are in bytes of the input (UTF-8), those in
the JSON in characters of the sentence.
"""

import gc
import time
from collections import deque
from collections.abc import Iterator
from concurrent.futures import Future, ThreadPoolExecutor
from dataclasses import dataclass, field
from functools import partial
from pathlib import Path

import enju_parser
import torch
from enju_parser.enju import EnjuGrammar, EnjuOutput, enju_base_form

from .core import Analyzer, Options, _check_number, model_grammar
from .data import length_batches
from .forest_model import KINDS, forest_scores
from .pos import EnjuPosClassifier
from .preprocess import (
    Sentence,
    clean,
    enju_encoder_word,
    line_sentences,
    sentences,
    word_sentences,
)


@dataclass
class EnjuWord:
    surface: str
    base: str
    pos: str
    start: int  # character offsets in the text
    end: int


@dataclass
class EnjuParse:
    """An output of the parser (the dict of enju_parser.enju.EnjuOutput.write,
    of the same keys)."""
    score: float | None
    xml: str
    so: str
    dep: str
    # predicate-argument relations of each tree: {"head": word or None,
    # "pas": [(word, predicate, [(label, word or None)])]}
    relations: list[dict]
    sign: str | None = None  # the signs in JSON (a line), if asked for
    json: str = ""  # the XML as JSON (a line)
    # the sign of each phrase (an enju_parser.FeatureStructure of the
    # workspace of `EnjuPipeline.parse_signs`) by its id (c0, ...); else None
    sign_nodes: dict[str, "enju_parser.FeatureStructure"] | None = None


@dataclass
class EnjuResult:
    text: str  # the sentence
    start: int  # its character offsets in the input
    end: int
    words: list[EnjuWord]  # the words given to the parser
    status: str  # parse_status: enju_parser.SUCCESS, FRAGMENTAL, or why not parsed
    parses: list[EnjuParse] = field(default_factory=list)  # the outputs (one if not parsed)


@dataclass(frozen=True)
class EnjuOptions(Options):
    """The settings of the pipeline: those of the analysis (core.Options)
    and of the pipeline's own."""
    signs: bool = False  # the output of the signs too
    # Sentences sorted by length together, so that the encoder's batches have
    # little padding (not in the stream mode of the command line).
    sort_window: int = 1024
    # Threads parsing sentences, while the encoder and the disambiguation
    # model run (0: one step after another in this thread).  The sentences
    # of a window parsed ahead are kept until they are written.
    threads: int = 2

    def check(self):
        super().check()
        if not isinstance(self.signs, bool):
            raise TypeError("Options.signs: not a bool")
        _check_number("sort_window", self.sort_window, int, lambda x: x > 0, "> 0")
        _check_number("threads", self.threads, int, lambda x: 0 <= x <= 256, "from 0 to 256")


class EnjuPipeline:
    """The pipeline; `close` it (or use it in a `with` statement) to stop its
    threads.

    Threads (with `EnjuOptions.threads` > 0): the calling thread tags and scores
    (and calls the ByteOffsets in order); the parsing threads parse, each with
    a parser of its own; the output thread writes the outputs in order with
    `self.parser`, which no other thread uses.  Each counter of `stats` and
    `times` has one writer: "words", "widened", "encoder", "parse" and
    "score" the calling thread, the others the output thread.  Without
    threads, all is done in the calling thread, in the same order."""

    def __init__(self, model: Path, tagger: Path | None = None, grammar: Path | None = None, device=None,
                 options: EnjuOptions | None = None):
        """`model`, `tagger` and `grammar` as for `core.Analyzer` (the
        supertagger and the grammar default to the model's own); `device`: a
        torch.device or its name (default: a GPU if there is one)."""
        # the models, loaded as for any grammar, with the Enju grammar's output
        options = options if options is not None else EnjuOptions()
        if not isinstance(options, EnjuOptions):
            raise TypeError(f"options: {type(options).__name__}, not EnjuOptions")
        if not isinstance(grammar, EnjuGrammar):  # a path (the Enju grammar, with its output)
            grammar = EnjuGrammar(str(grammar if grammar is not None else model_grammar(model)))
        self.analyzer = a = Analyzer(model, tagger, grammar, device, options)
        self.device, self.options, self.betas = a.device, a.options, a.betas
        self.model, self.tagger, self.grammar, self.forest_vocab = a.model, a.tagger, a.grammar, a.forest_vocab
        options = a.options
        # the POS tags of the words, for their base forms
        self.pos = EnjuPosClassifier.load(a.tagger_path).to(self.device).eval()
        self.parser = a.parser  # for the output
        self.enju_output = EnjuOutput(self.grammar)
        threads = options.threads > 0
        self.pool = ThreadPoolExecutor(options.threads) if threads else _InThisThread()
        # the output in a thread of its own (in order)
        self.writer = ThreadPoolExecutor(1) if threads else _InThisThread()
        # widened: parses again with a wider beam (a sentence may have several)
        self.stats = {"sentences": 0, "parsed": 0, "fragmental": 0, "retries": 0, "widened": 0,
                      "words": 0}
        # seconds spent in each stage
        self.times = {"encoder": 0.0, "parse": 0.0, "score": 0.0, "output": 0.0}

    def close(self):
        """Stops the threads; the sentences not yet parsed are dropped."""
        self.pool.shutdown(cancel_futures=True)
        self.writer.shutdown(cancel_futures=True)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def parse_text(self, text: str, one_per_line: bool = False, batch_size: int = 32,
                   max_sentences: int | None = None, nbest: int | None = None,
                   signs: bool | None = None) -> list[EnjuResult]:
        """Parses running text (split into sentences, or one sentence per
        line); only the first `max_sentences` sentences, if given.  `nbest`
        and `signs`, if given, replace those of the options.  Characters
        that XML does not allow are replaced (preprocess.clean)."""
        text = clean(text)
        return self._parse_all(text, line_sentences(text) if one_per_line else sentences(text),
                               batch_size, max_sentences, nbest, signs)

    def parse_tokens(self, sents: list[list[str]], batch_size: int = 32,
                     max_sentences: int | None = None, nbest: int | None = None,
                     signs: bool | None = None) -> list[EnjuResult]:
        """Parses tokenized sentences (words in the Penn Treebank style), the
        words as they are (empty ones left out; an empty sentence is an empty
        line); the text of the results has the words joined with spaces, a
        sentence per line.  Only the first `max_sentences` sentences, if
        given; `nbest` and `signs` as for `parse_text`."""
        text, words = word_sentences(sents)
        return self._parse_all(text, words, batch_size, max_sentences, nbest, signs)

    def parse_signs(self, text: str, workspace: "enju_parser.Workspace", one_per_line: bool = False,
                    batch_size: int = 32, max_sentences: int | None = None,
                    nbest: int | None = None) -> list[EnjuResult]:
        """Parses running text as `parse_text`, with the signs of the phrases
        copied into `workspace` (a Workspace over the grammar's type system):
        `EnjuParse.sign_nodes` has the sign of each phrase by its id.
        The copies take time: `parse_text` makes none."""
        text = clean(text)
        sents = line_sentences(text) if one_per_line else sentences(text)
        return list(self.parse_iter(text, _first(sents, max_sentences), ByteOffsets(text, 0), batch_size,
                                    nbest=nbest, workspace=workspace))

    def _parse_all(self, text: str, sents: list[Sentence], batch_size: int, max_sentences: int | None,
                   nbest: int | None, signs: bool | None) -> list[EnjuResult]:
        return list(self.parse_iter(text, _first(sents, max_sentences), ByteOffsets(text, 0), batch_size,
                                    nbest=nbest, signs=signs))

    @torch.no_grad()
    def parse_iter(self, text: str, sents: list[Sentence], offsets: "ByteOffsets",
                   batch_size: int = 32, window: int | None = None, nbest: int | None = None,
                   signs: bool | None = None, workspace=None) -> Iterator[EnjuResult]:
        """Results of sentences of `text`, in order; `offsets` gives the byte
        offsets in the input (for the stand-off format); `nbest` and `signs`
        as for `parse_text`, `workspace` as for `parse_signs` (with parsing
        threads the signs are read after the last result: the workspace is
        written while later sentences are processed).  The sentences are
        processed a window (default: `sort_window`) at a time: the
        supertagger runs on batches of `batch_size` sentences of similar
        lengths (less padding), the rest on batches of `batch_size` in order.
        With parsing threads, the sentences of a window are parsed while the
        next window is tagged; batch by batch, the tagging is interleaved with
        the scoring of the previous window (the device does not wait for the
        CPU, nor the output thread for the tagging), and the results are
        taken in order as they are written.  Without threads, each step is
        done when it is submitted."""
        if batch_size < 1:
            raise ValueError(f"batch_size {batch_size} is not positive")
        window = max(window or self.options.sort_window, batch_size)
        output = _Output(self.options.nbest if nbest is None else nbest,
                         self.options.signs if signs is None else signs, workspace)
        _check_number("nbest", output.nbest, int, lambda x: x > 0, "> 0")
        outputs = deque()  # of the sentences scored, in order
        scoring = iter(())  # the batches of the previous window, scored one by one
        jobs = {}
        try:
            for k in range(0, len(sents), window):
                ws = sents[k:k + window]
                words = [[t.surface for t in s.tokens] for s in ws]
                self.stats["words"] += sum(map(len, words))
                tagged = {}
                for _ in self._tag_steps(words, batch_size, tagged):
                    outputs.extend(next(scoring, ()))
                    yield from _taken(outputs, window)
                for outs in scoring:
                    outputs.extend(outs)
                    yield from _taken(outputs, window)
                jobs = self._submit_tagged(words, tagged)
                scoring = self._score_batches(text, ws, jobs, offsets, batch_size, output)
            for outs in scoring:
                outputs.extend(outs)
                yield from _taken(outputs, window)
            while outputs:
                yield outputs.popleft().result()
        finally:
            # stopped early (an error, or the results not all taken): the
            # sentences not yet parsed or written are dropped
            for f in [*outputs, *jobs.values()]:
                f.cancel()

    def _tag_steps(self, words: list[list[str]], batch_size: int, tagged: dict) -> Iterator[None]:
        """Tags the nonempty sentences (`words`) within the parser's limit
        of words, in batches of similar lengths, adding their results to
        `tagged` by index: (word vectors, log p of the lexical entries, ids of
        the POS tags), or None for a sentence too long for the supertagger;
        yields after each batch.  A batch is started on
        the device before the results of the previous one are taken: the
        CPU's work overlaps the device's."""
        # (not those over the parser's limit, which are not parsed)
        limit = self.options.max_sentence_length
        batches = length_batches((i for i, w in enumerate(words) if 0 < len(w) <= limit), lambda i: len(words[i]),
                                 batch_size)
        running = None
        for k, batch in enumerate(batches + [None]):
            t0 = time.perf_counter()
            started = None
            if batch is not None:
                started = (batch, self.tagger.tag_start([[enju_encoder_word(w) for w in words[i]] for i in batch],
                                                        self.device, self.pos.predict))
            if running:
                tagged.update(zip(running[0], self.tagger.tag_end(running[1])))
            running = started
            self.times["encoder"] += time.perf_counter() - t0
            if k > 0:
                yield

    def _submit_tagged(self, words: list[list[str]], tagged: dict) -> dict:
        """The parses (see `_submit`) of the sentences tagged (see
        `_tag_steps`), by index; submitted in order, so that the batches are
        scored as they are parsed."""
        return {i: self._submit(words[i], *t) for i, t in sorted(tagged.items()) if t is not None}

    def _submit(self, words: list[str], vector, logp, pos: torch.Tensor) -> Future:
        """The parse of a sentence (see `_parse_one`) in a parsing thread."""
        return self.pool.submit(lambda: self._parse_one(self.analyzer.thread_parser(), words, vector, logp, pos))

    def _parse_one(self, parser, words: list[str], vector, logp, pos: torch.Tensor):
        """(input words, status, forest as arrays for the model, parsed,
        widened, seconds) of a sentence, parsed with the narrowest beam that
        gives a parse (the lexical entries chosen, the sentence parsed again
        with wider beams and the forest made into arrays by the parser,
        without the GIL: see Parser.parse_tagged)."""
        t = time.perf_counter()
        ws = [{"surface": w, "base": enju_base_form(w, p), "pos": p} for w, p in zip(words, self.pos.tags(pos))]
        status, f, p, widened = self.analyzer.parse_tagged(parser, ws, vector, logp)
        return ws, status, f, p, widened, time.perf_counter() - t

    def _score_batches(self, text: str, sents: list[Sentence], jobs: dict, offsets: "ByteOffsets",
                       batch_size: int, output: "_Output") -> Iterator[list]:
        """The results (futures) of sentences being parsed (`jobs`, by index;
        the others are not parsed, see `_finish_batch`), scored in batches of
        `batch_size` in order: one batch at each step."""
        for k in range(0, len(sents), batch_size):
            batch = range(k, min(k + batch_size, len(sents)))
            yield self._finish_batch(text, [sents[i] for i in batch],
                                     {i - k: jobs[i].result() for i in batch if i in jobs}, offsets, output)

    def _finish_batch(self, text: str, sents: list[Sentence], done: dict, offsets: "ByteOffsets",
                      output: "_Output") -> list:
        """Results (futures) of sentences, some parsed: the results of
        `_parse_one` by index (`done`).  The others are empty, or too long for
        the supertagger."""
        # score the forests together
        parsed, forests, inputs = [None] * len(sents), [], {}
        for i, (ws, status, f, p, widened, seconds) in sorted(done.items()):
            inputs[i] = ws
            self.stats["widened"] += widened
            self.times["parse"] += seconds
            parsed[i] = (status, p)
            if f is not None:
                forests.append((i, f))
        t2 = time.perf_counter()
        scores = {}
        if forests:
            for (i, _), s in zip(forests, forest_scores(self.model, [f for _, f in forests], self.device)):
                scores[i] = [s[k].tolist() for k in KINDS]
        self.times["score"] += time.perf_counter() - t2
        # outputs in the order of the sentences (in the output thread, in
        # the order they are submitted)
        results = []
        for i, s in enumerate(sents):
            sentence = text[s.start:s.end]
            start = offsets(s.start)
            spans = _byte_spans(sentence, [(t.start - s.start, t.end - s.start) for t in s.tokens])
            unparsed = (enju_parser.EMPTY_LINE if not s.tokens else self.analyzer.unparsed_status(len(s.tokens)), None)
            job = partial(self._output, s, sentence, start, spans, *(parsed[i] or unparsed),
                          scores.get(i), inputs.get(i, []), output)
            results.append(self.writer.submit(job))
        return results

    def _output(self, s: Sentence, sentence: str, start: int, spans: list, status: str, p, scores,
                inputs: list, output: "_Output") -> EnjuResult:
        """The result of a sentence: its output by the parser (`p` None: not
        parsed, with `status`)."""
        t = time.perf_counter()
        o = self.options
        self.stats["sentences"] += 1
        if p is None:
            outs = [self.enju_output.write_failure(self.parser, status, sentence, spans, start, output.signs)]
            if status == enju_parser.EMPTY_LINE:
                outs[0]["dep"] = "Empty line\n\n"
        else:
            status, outs, retries = self.enju_output.write(
                self.parser, p, *scores, sentence, spans, start, o.max_tries, o.fragments, o.fragment_penalty,
                output.nbest, output.signs, output.workspace)
            self.stats["parsed"] += status == enju_parser.SUCCESS
            self.stats["fragmental"] += status == enju_parser.FRAGMENTAL
            self.stats["retries"] += retries
        ws = [EnjuWord(w["surface"], w["base"], w["pos"], t.start, t.end) for t, w in zip(s.tokens, inputs)]
        result = EnjuResult(sentence, s.start, s.end, ws, status,
                        [EnjuParse(**o) for o in outs])
        self.times["output"] += time.perf_counter() - t
        return result


@dataclass(frozen=True)
class _Output:
    """The settings of the output of the sentences of a call."""
    nbest: int
    signs: bool
    workspace: object = None  # an enju_parser.Workspace for the signs


def _first(sents: list[Sentence], n: int | None) -> list[Sentence]:
    """The first `n` sentences (all if None)."""
    if n is not None and (isinstance(n, bool) or not isinstance(n, int) or n < 0):
        raise ValueError(f"max_sentences {n!r} is not an int >= 0")
    return sents[:n]


def freeze_loaded():
    """For a program that has loaded its pipeline: the objects made so far
    (the model, the grammar, the vocabularies) live as long as the program,
    so the garbage collector need not look at them again and again (gc.freeze;
    a process-wide setting, hence not done by EnjuPipeline itself)."""
    gc.collect()
    gc.freeze()


def byte_len(s: str) -> int:
    return len(s.encode())


def _byte_spans(text: str, spans: list[tuple[int, int]]) -> list[tuple[int, int]]:
    """Character spans in `text` as byte spans (in linear time if they do
    not overlap)."""
    out, pos, byte = [], 0, 0
    for start, end in spans:
        byte = byte + byte_len(text[pos:start]) if start >= pos else byte_len(text[:start])
        b = byte + byte_len(text[start:end])
        out.append((byte, b))
        pos, byte = end, b
    return out


def _taken(outputs: deque, limit: int) -> Iterator["EnjuResult"]:
    """The results at the head of `outputs` (futures) that are done, and
    more while there are over `limit`."""
    while outputs and (len(outputs) > limit or outputs[0].done()):
        yield outputs.popleft().result()


class _InThisThread:
    """An executor without threads: each job is done when it is submitted."""

    def submit(self, f, *args) -> Future:
        future = Future()
        try:
            future.set_result(f(*args))
        except BaseException as e:  # noqa: BLE001 - raised by result(), as from a thread
            future.set_exception(e)
        return future

    def shutdown(self, wait=True, cancel_futures=False):
        pass


class ByteOffsets:
    """Byte offsets of increasing character positions of a text."""

    def __init__(self, text: str, base: int):
        self.text, self.pos, self.byte = text, 0, base

    def __call__(self, pos: int) -> int:
        self.byte += byte_len(self.text[self.pos:pos])
        self.pos = pos
        return self.byte
