"""The enju command: parsing with the Enju grammar, and training and
evaluating the models.

    enju train --train DATA... --dev DATA... --out TAGGER [--config TOML]
    enju eval --model TAGGER --data DATA...
    enju train-pos --model TAGGER --train DATA... --dev DATA...
    enju make-forests --grammar TOML --tagger TAGGER --data TREEBANK --out FORESTS [--config TOML]
    enju train-forest --train FORESTS... --dev FORESTS... --out MODEL [--grammar TOML] [--config TOML]
    enju decode-forest --model MODEL --data FORESTS --out TREES
    enju train-punkt --input TEXT --out punkt.json [--tokenized]
    enju parse --model MODEL [--grammar TOML] [-d|-xml|-so|-json|--format sign] [-nt] [-N n] < text
    enju serve --model MODEL [--grammar TOML] [--port 8000]

The training data is JSON lines (see data.py): the supertagger's (DATA:
words and templates; with "pos", the POS tags of train-pos) and the
disambiguation model's (TREEBANK: words and derivations), made by
enju3-devel.  The words are in the Penn Treebank's style, as the Enju
pipeline gives them to the parser: its tokens of quotes are given to the
encoder as the character (preprocess.enju_encoder_word).  The
settings of training are those of config.py: a configuration file
(--config) and the options of each command.
"""

import argparse
import json
import os
import stat
import sys
import time
from pathlib import Path

import torch

from . import config, core, forest_model, pipeline, tagger_train, web
from . import preprocess
from .data import TaggedSentence, TreebankSentence, check_output_file, read_tagged, read_treebank
from .model import Supertagger, default_device
from .pos import EnjuPosConfig, train_enju_pos
from .preprocess import clean, enju_encoder_word, line_sentences, sentences, token_sentences


def model_dir(s: str) -> Path:
    """An argument naming a model: a directory with its config.json."""
    path = existing_dir(s)
    if not (path / "config.json").is_file():
        raise argparse.ArgumentTypeError(f"{s}: not a model (no config.json)")
    return path


def supertagger_dir(s: str) -> Path:
    """An argument naming a supertagger: a directory with its labels.json."""
    path = existing_dir(s)
    if not (path / "labels.json").is_file():
        raise argparse.ArgumentTypeError(f"{s}: " + ("a disambiguation model, not a supertagger"
                                                      if (path / "forest_model.pt").exists()
                                                      else "not a supertagger (no labels.json)"))
    return path


def existing_dir(s: str) -> Path:
    path = Path(s)
    if not path.is_dir():
        raise argparse.ArgumentTypeError(f"{s}: " + ("not a directory" if path.exists() else "no such directory"))
    return path


def existing_file(s: str) -> Path:
    path = Path(s)
    if not path.is_file():
        raise argparse.ArgumentTypeError(f"{s}: " + ("not a file" if path.exists() else "no such file"))
    return path


def add_model_options(p):
    """The model of parse and serve, and its grammar and supertagger."""
    p.add_argument("--grammar", type=existing_file, help="grammar.toml (default: the model's, MODEL/grammar)")
    p.add_argument("--tagger", type=existing_dir,
                   help="supertagger with a POS classifier (not for a model trained with --finetune, "
                        "which has its own)")
    p.add_argument("--model", type=model_dir, required=True, help="disambiguation model")


def open_file(path: str, mode: str):
    """A file of the input (binary, see `decoded`) or the output; an error
    message (and exit) if it cannot be opened."""
    try:
        return open(path, mode) if "b" in mode else open(path, mode, encoding="utf-8")
    except OSError as e:
        sys.exit(f"enju: {path}: {e.strerror}")


BOM = "\ufeff"


def same_file(f, g) -> bool:
    """Whether the open file `f` (the input) and the file named `g` or the
    open file `g` (the standard output) are the same regular file."""
    try:
        a = os.fstat(f.fileno())
        b = os.stat(g) if isinstance(g, str) else os.fstat(g.fileno())
    except (OSError, ValueError):
        return False
    return stat.S_ISREG(a.st_mode) and (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino)


def decoded(data: bytes, byte: int, name: str) -> str:
    """The text of input bytes (UTF-8) at byte offset `byte`; an error
    message (and exit) if they are not UTF-8."""
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError as e:
        sys.exit(f"enju: {name}: not UTF-8 at byte {byte + e.start}: {e.reason}")


def input_lines(f, name: str):
    """The lines of the input (binary) as they come, decoded, with the byte
    offset of each; without the byte order mark at the start."""
    byte = 0
    for data in f:
        line, start = decoded(data, byte, name), byte
        if byte == 0 and line.startswith(BOM):
            line, start = line[1:], len(BOM.encode())
        yield line, start
        byte += len(data)


def positive(convert, zero=False):
    """An argument type: a number (by `convert`) over 0, or at least 0."""
    def check(s: str):
        x = convert(s)
        if not (x >= 0 if zero else x > 0) or x != x:  # NaN
            raise argparse.ArgumentTypeError(f"{s}: not a number {'>= 0' if zero else '> 0'}")
        if isinstance(x, int) and x >= 2**63:
            raise argparse.ArgumentTypeError(f"{s}: too large")
        return x
    return check


def betas(s: str) -> list[float]:
    """The argument of --beta: numbers from 0 to 1, comma-separated."""
    try:
        bs = [float(b) for b in s.split(",")]
    except ValueError:
        raise argparse.ArgumentTypeError(f"{s}: not numbers separated by commas") from None
    if not all(0 <= b <= 1 for b in bs):
        raise argparse.ArgumentTypeError(f"{s}: not numbers from 0 to 1")
    return bs


def port(s: str) -> int:
    """The argument of --port: 0 to 65535."""
    try:
        x = int(s)
    except ValueError:
        x = -1
    if not 0 <= x <= 65535:
        raise argparse.ArgumentTypeError(f"{s}: not a port number (0 to 65535)")
    return x


def memory(s: str) -> float:
    """The argument of --max-memory: GiB over 0, under 16."""
    x = float(s)
    if not 0 < x < 16:
        raise argparse.ArgumentTypeError(f"{s}: not a number over 0 and under 16")
    return x


def add_run_options(p, max_time: float | None = None):
    """The settings of a run (pipeline.EnjuOptions), for parse and serve
    (with its default of --max-time)."""
    d = pipeline.EnjuOptions(max_time=max_time)
    p.add_argument("--beta", type=betas, default=list(d.betas),
                   help="keep lexical entries with p >= beta * p(best) of the word; a comma-separated "
                        "list (e.g. 0.01,0.001) parses a sentence that has no parse again with the "
                        f"next, wider beam (default: {','.join(map(str, d.betas))})")
    p.add_argument("--max-tries", type=positive(int), default=d.max_tries,
                   help="derivations tried when the semantics cannot be built")
    p.add_argument("--max-sentence-length", "-W", type=positive(int), default=d.max_sentence_length,
                   help=f"words of a sentence the parser takes (default: {d.max_sentence_length})")
    p.add_argument("--max-edges", "-E", type=positive(int), default=d.max_edges,
                   help=f"edges of the chart (default: {d.max_edges:,})")
    p.add_argument("--max-memory", type=memory, default=d.max_memory,
                   help=f"GiB of the parser's store of feature structures, under 16 (default: {d.max_memory:g})")
    p.add_argument("--max-time", type=positive(float), default=d.max_time,
                   help=f"seconds of parsing a sentence (default: {d.max_time or 'no limit'})")
    p.add_argument("--max-constituent-length", "-C", type=positive(int), default=d.max_constituent_length,
                   help="words of a phrase that neither starts nor ends the sentence "
                        f"(default: {d.max_constituent_length or 'no limit'}); "
                        "parsing time is then linear in the length of the sentence")
    p.add_argument("--cell-beam-edges", type=positive(int, zero=True), default=d.cell_beam_edges or 0,
                   help="keep the edges of a cell of the chart at least as good as its N-th best by their inside "
                        "scores (the best sum of the log p of their lexical entries; ties kept) "
                        f"(default: {d.cell_beam_edges or 0}; 0: all)")
    p.add_argument("--cell-beam-width", type=positive(float, zero=True), default=d.cell_beam_width,
                   help="keep the edges of a cell whose inside score is at most this much below the best one "
                        f"(default: {d.cell_beam_width or 'no limit'})")
    p.add_argument("--no-fragments", action="store_true",
                   help="no fragmental parse of a sentence without a parse")
    p.add_argument("--fragment-penalty", type=positive(float, zero=True), default=d.fragment_penalty,
                   help="cost of each fragment of a fragmental parse (in scores of the model)")
    p.add_argument("--bf16", action=argparse.BooleanOptionalAction,
                   help="run the encoder in bfloat16 (default: on a GPU; --no-bf16: float32)")
    p.add_argument("--sort-window", type=positive(int), default=d.sort_window,
                   help="sentences sorted by length together, so that the batches of the encoder have little "
                        f"padding (default: {d.sort_window}; `enju parse --stream` does not sort)")
    p.add_argument("--threads", type=positive(int, zero=True), default=d.threads,
                   help="threads parsing sentences, while the encoder and the disambiguation model run "
                        f"(default: {d.threads}; 0: one step after another)")


def options_of(args, **kw) -> pipeline.EnjuOptions:
    """The options of a run from the command line (cli.add_run_options)."""
    return pipeline.EnjuOptions(betas=tuple(args.beta), max_tries=args.max_tries,
                            max_sentence_length=args.max_sentence_length, max_edges=args.max_edges,
                            max_memory=args.max_memory, max_time=args.max_time,
                            max_constituent_length=args.max_constituent_length,
                            cell_beam_edges=args.cell_beam_edges or None,  # 0: all
                            cell_beam_width=args.cell_beam_width, fragments=not args.no_fragments,
                            fragment_penalty=args.fragment_penalty, bf16=args.bf16,
                            sort_window=args.sort_window, threads=args.threads, **kw)


def train_punkt(args):
    """The parameters of the sentence splitter (preprocess.train_punkt) from
    text, a sentence per line (tokenized: detokenized first)."""
    try:
        check_output_file(args.out, [args.input])
    except ValueError as e:
        sys.exit(f"enju: {e}")
    with open_file(args.input, "rb") as f:
        text = decoded(f.read(), 0, args.input).removeprefix(BOM)
    lines = [line for line in text.split("\n") if line.strip()]
    if not lines:
        sys.exit(f"enju: {args.input}: no sentences")
    text = "\n".join(preprocess.detokenize(line.split()) if args.tokenized else line for line in lines)
    params = preprocess.train_punkt(text)
    args.out.write_text(json.dumps(params, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"{len(lines)} sentences: {len(params['abbrev_types'])} abbreviations, "
          f"{len(params['collocations'])} collocations, {len(params['sent_starters'])} sentence starters")


def parse(args, device):
    """The parse command, in two modes:
      - batch (default): the whole input is read, and sentences are processed
        `batch_size` at a time (the encoder and the disambiguation model run on
        a batch together; the encoder on sentences of similar lengths);
      - stream: the input is processed as it comes, a line at a time (a line
        break ends a sentence), and each result is written at once."""
    start = time.time()
    if args.nbest > 1 and args.format == "dep":
        sys.exit("enju: n-best output (-N) is in the XML, stand-off, JSON or sign format "
                 "(-xml, -so, -json, --format sign) only")
    for opt in ("input", "output"):  # "-": the standard input or output
        if getattr(args, opt) == "":
            sys.exit(f"enju: --{opt}: an empty file name")
        if getattr(args, opt) == "-":
            setattr(args, opt, None)
    # the input first, not to load the model in vain; the output is opened
    # (and an existing file emptied) once the model is loaded
    name = args.input or "standard input"
    if args.input is None and sys.stdin is None or args.output is None and sys.stdout is None:
        sys.exit("enju: the standard input or output is closed")
    inp = sys.stdin.buffer if args.input is None else open_file(args.input, "rb")
    if same_file(inp, args.output or sys.stdout):
        sys.exit(f"enju: {args.output or 'standard output'}: the output is the input")
    if not args.stream:  # read (and checked) before the model is loaded
        text, byte = decoded(inp.read(), 0, name), 0
        if text.startswith(BOM):
            text, byte = text[1:], len(BOM.encode())
    p = load_pipeline(args, device, options_of(args, nbest=args.nbest, signs=args.format == "sign"))
    if not args.output and hasattr(sys.stdout, "reconfigure"):  # in UTF-8 as a file is, whatever the locale
        sys.stdout.reconfigure(encoding="utf-8")
    out = open_file(args.output, "w") if args.output else sys.stdout
    pipeline.freeze_loaded()
    split = (token_sentences if args.tokenized
             else line_sentences if args.one_per_line else sentences)
    loaded = time.time()
    if args.stream:
        batch_size = args.batch_size or 1
        pieces = input_lines(inp, name)
    else:
        batch_size = args.batch_size or 32
        pieces = [(text, byte)]
    try:
        with p:
            for text, byte_base in pieces:
                text = clean(text)
                sents = split(text)
                offsets = pipeline.ByteOffsets(text, byte_base)
                window = batch_size if args.stream else None
                for r in p.parse_iter(text, sents, offsets, batch_size, window):
                    for x in r.parses:
                        out.write(getattr(x, args.format))
                    if args.stream:
                        out.flush()
        out.flush()
        if args.output:
            out.close()
    except BrokenPipeError:
        raise
    except OSError as e:  # e.g. the disk is full
        if not args.output:
            os.dup2(os.open(os.devnull, os.O_WRONLY), sys.stdout.fileno())
        sys.exit(f"enju: {args.output or 'standard output'}: {e.strerror or e}")
    st = p.stats
    print(f"{st['sentences']} sentences, {st['parsed']} parsed, {st['fragmental']} fragmental, "
          f"{st['widened']} parses again with a wider beam, "
          f"{st['retries']} derivations retried after semantics failed; {time.time() - loaded:.1f}s "
          f"(+{loaded - start:.1f}s loading)", file=sys.stderr)
    n = max(1, st["sentences"])
    print("time per sentence: " + ", ".join(f"{k} {1000 * v / n:.1f} ms" for k, v in p.times.items())
          + f" (beta {','.join(map(str, p.betas))}; {st['words'] / n:.1f} words/sentence)", file=sys.stderr)


# The default limit of serve on the seconds of parsing a sentence, so that a
# request does not hold up the server for long.
SERVE_MAX_TIME = 10.0


def load_pipeline(args, device, options: pipeline.EnjuOptions) -> pipeline.EnjuPipeline:
    """The pipeline of parse and serve; an error loading the models is a
    message."""
    try:
        p = pipeline.EnjuPipeline(args.model, args.tagger, args.grammar, device, options)
    except (ValueError, OSError, KeyError) as e:
        # (a message may quote a long line of the file)
        sys.exit("enju: " + "\n".join(line[:200] for line in str(e).splitlines()))
    if args.tagger is not None and p.model.tagger is not None:
        print(f"enju: --tagger {args.tagger} not used: the model has its own supertagger", file=sys.stderr)
    return p


def training_command(f):
    """A training command: an error of the data, the paths or the models
    (ValueError, OSError) is a message."""
    def run(*args):
        try:
            return f(*args)
        except (ValueError, OSError) as e:
            sys.exit(f"enju: {str(e).strip().splitlines()[0] if str(e).strip() else type(e).__name__}")
    return run


def encoder_words(words: list) -> list[str]:
    """The words of the Enju data (strings, or dicts with `surface`) as the
    encoder takes them (enju_encoder_word)."""
    return [enju_encoder_word(core._surface(w)) for w in words]


def read_enju_tagged(paths: list[Path]) -> list[TaggedSentence]:
    """The supertagger's data of the Enju grammar, the words as the encoder
    takes them."""
    return [TaggedSentence(encoder_words(s.words), s.templates, s.extra) for p in paths for s in read_tagged(p)]


def read_enju_pos(paths: list[Path]) -> list[tuple[list[str], list[str]]]:
    """The words (as the encoder takes them) and POS tags of the Enju data."""
    out = []
    for p in paths:
        for k, s in enumerate(read_tagged(p), 1):
            pos = s.extra.get("pos")
            if not isinstance(pos, list) or len(pos) != len(s.words) or not all(isinstance(t, str) for t in pos):
                raise ValueError(f"{p}: sentence {k}: not a list of the POS tags of its words (\"pos\")")
            out.append((encoder_words(s.words), pos))
    return out


def read_enju_treebank(paths: list[Path]) -> list[TreebankSentence]:
    """The disambiguation model's data of the Enju grammar, the words as the
    encoder takes them."""
    return [TreebankSentence(encoder_words(s.words), s.tree, s.extra) for p in paths for s in read_treebank(p)]


@training_command
def train_tagger(a, device):
    c = config.from_arguments(a, config.SupertaggerConfig, "supertagger")
    tagger_train.train_supertagger(read_enju_tagged(a.train), read_enju_tagged(a.dev), a.out, c, device)


@training_command
def train_pos(a, device):
    c = config.from_arguments(a, EnjuPosConfig, "pos")
    train, dev = read_enju_pos(a.train), read_enju_pos(a.dev)
    train_enju_pos(a.model, train, dev, c, device)


@training_command
def eval_tagger(a, device):
    data = read_enju_tagged(a.data)
    model = Supertagger.load(a.model).to(device)
    data = tagger_train.fitting(model, data)
    if not any(s.words for s in data):
        raise ValueError("no words in the data")
    print(tagger_train.show(tagger_train.evaluate(model, data, device, tuple(a.betas), a.batch_size)))


@training_command
def make_forests(a, device):
    c = config.from_arguments(a, config.ForestsConfig, "forests")
    out = check_output_file(a.out, [a.data, a.grammar])
    core.make_forests(a.grammar, a.tagger, read_enju_treebank([a.data]), out, c, device)


@training_command
def train_forest(a, device):
    c = config.from_arguments(a, config.ForestModelConfig, "forest_model")
    forest_model.train(a.train, a.dev, a.out, c, a.grammar, device)


@training_command
def decode_forest(a, device):
    forest_model.decode(a.model, a.data, check_output_file(a.out, [a.data]), device, a.batch_size)


def main():
    p = argparse.ArgumentParser(prog="enju")
    sub = p.add_subparsers(required=True)

    def dev_of(a):
        if not a.device:
            return default_device()
        try:
            device = torch.device(a.device)
        except (RuntimeError, ValueError):
            sys.exit(f"enju: --device {a.device}: not a device of PyTorch (cpu, cuda, mps, ...)")
        available = {"cuda": torch.cuda.is_available, "mps": torch.backends.mps.is_available}
        if not available.get(device.type, lambda: True)():
            sys.exit(f"enju: --device {a.device}: not available on this machine")
        return device

    def training(name, help, cls=None):
        """A training command: --device, and --config and the options of `cls`."""
        c = sub.add_parser(name, help=help)
        c.add_argument("--device")
        if cls is not None:
            c.add_argument("--config", type=existing_file,
                           help="the settings of training (TOML, a table for each step; see config.py)")
            config.add_arguments(c, cls)
        return c

    t = training("train", "train the supertagger", config.SupertaggerConfig)
    t.add_argument("--train", type=existing_file, nargs="+", required=True,
                   help="the training data: words and templates (JSON lines)")
    t.add_argument("--dev", type=existing_file, nargs="+", required=True, help="the development data")
    t.add_argument("--out", type=Path, required=True,
                   help="the model of the best epoch (dev accuracy); the model of each epoch N is in OUT/epoch-N "
                        "too")
    t.set_defaults(func=lambda a: train_tagger(a, dev_of(a)))

    pt = training("train-pos", "train a POS classifier on the supertagger's frozen encoder", EnjuPosConfig)
    pt.add_argument("--model", type=supertagger_dir, required=True, help="the supertagger (updated)")
    pt.add_argument("--train", type=existing_file, nargs="+", required=True,
                    help="the training data: words, templates and POS tags (JSON lines)")
    pt.add_argument("--dev", type=existing_file, nargs="+", required=True, help="the development data")
    pt.set_defaults(func=lambda a: train_pos(a, dev_of(a)))

    e = training("eval", "evaluate the supertagger")
    e.add_argument("--model", type=supertagger_dir, required=True)
    e.add_argument("--data", type=existing_file, nargs="+", required=True,
                   help="words and templates (JSON lines)")
    e.add_argument("--batch-size", type=positive(int), default=config.SupertaggerConfig.eval_batch_size)
    e.add_argument("--betas", type=float, nargs="+", default=list(config.SupertaggerConfig.eval_betas),
                   help="the beams evaluated")
    e.set_defaults(func=lambda a: eval_tagger(a, dev_of(a)))

    q = training("make-forests", "the forests of the disambiguation model's data, with the word vectors",
                 config.ForestsConfig)
    q.add_argument("--grammar", type=existing_file, required=True,
                   help="grammar.toml of the grammar with the supertagger's templates")
    q.add_argument("--tagger", type=supertagger_dir, required=True)
    q.add_argument("--data", type=existing_file, required=True, help="words and derivations (JSON lines)")
    q.add_argument("--out", type=Path, required=True)
    q.set_defaults(func=lambda a: make_forests(a, dev_of(a)))

    t2 = training("train-forest", "train the disambiguation model", config.ForestModelConfig)
    t2.add_argument("--train", type=existing_file, nargs="+", required=True, help="the forests (of make-forests)")
    t2.add_argument("--dev", type=existing_file, nargs="+", required=True)
    t2.add_argument("--out", type=Path, required=True,
                    help="the model of the last epoch; the model of each epoch N is in OUT/epoch-N too")
    t2.add_argument("--grammar", type=existing_file,
                    help="grammar.toml of the grammar (with the templates) the forests were made with: "
                         "copied into OUT/grammar, the grammar of the model")
    t2.set_defaults(func=lambda a: train_forest(a, dev_of(a)))

    c2 = training("decode-forest", "write the best derivation of each forest")
    c2.add_argument("--model", type=model_dir, required=True)
    c2.add_argument("--data", type=existing_file, required=True)
    c2.add_argument("--out", type=Path, required=True)
    c2.add_argument("--batch-size", type=positive(int), default=config.ForestModelConfig.eval_batch_size)
    c2.set_defaults(func=lambda a: decode_forest(a, dev_of(a)))

    sp = sub.add_parser("train-punkt", help="the parameters of the sentence splitter (Punkt) from text")
    sp.add_argument("--input", type=existing_file, required=True,
                    help="text, a sentence per line (e.g. the treebank's training part, by enju-devel text)")
    sp.add_argument("--tokenized", action="store_true",
                    help="the sentences are tokenized in the Penn Treebank style (detokenized first)")
    sp.add_argument("--out", type=Path, required=True,
                    help="the parameters (JSON; enju/punkt.json is the one used)")
    sp.set_defaults(func=train_punkt)

    pa = sub.add_parser("parse", help="parse running text (the whole pipeline)")
    add_model_options(pa)
    pa.add_argument("--format", choices=["dep", "xml", "so", "json", "sign"], default="dep",
                    help="predicate-argument relations (one per line), XML, stand-off, the XML "
                         "as JSON (a line per sentence), or that with the signs of the phrases "
                         "and words (default: dep)")
    pa.add_argument("-d", dest="format", action="store_const", const="dep", help="--format dep")
    pa.add_argument("-xml", dest="format", action="store_const", const="xml", help="--format xml")
    pa.add_argument("-so", dest="format", action="store_const", const="so", help="--format so")
    pa.add_argument("-json", dest="format", action="store_const", const="json", help="--format json")
    pa.add_argument("--input", help="text file (default or -: standard input)")
    pa.add_argument("--output", help="output file (default or -: standard output)")
    pa.add_argument("--one-per-line", action="store_true",
                    help="each line is a sentence (default: split the text into sentences)")
    pa.add_argument("--tokenized", "-nt", action="store_true",
                    help="each line is a tokenized sentence, words (in the Penn Treebank style) "
                         "separated by spaces")
    pa.add_argument("--nbest", "-N", type=positive(int), default=1,
                    help="output the N best parses of each sentence (not --format dep)")
    pa.add_argument("--stream", action="store_true",
                    help="process the input as it comes (a line at a time) and write "
                         "each result at once (default: read the whole input, then parse in batches)")
    pa.add_argument("--batch-size", type=positive(int),
                    help="sentences processed together (default: 32, or 1 with --stream)")
    add_run_options(pa)
    pa.add_argument("--device")
    pa.set_defaults(func=lambda a: parse(a, dev_of(a)))

    sv = sub.add_parser("serve", help="a web page to parse sentences and see the results")
    add_model_options(sv)
    add_run_options(sv, max_time=SERVE_MAX_TIME)
    sv.add_argument("--host", default="127.0.0.1")
    sv.add_argument("--port", type=port, default=8000)
    sv.add_argument("--device")
    sv.set_defaults(func=lambda a: web.main(a, lambda: load_pipeline(a, dev_of(a), options_of(a))))

    args = p.parse_args()
    try:
        args.func(args)
    except KeyboardInterrupt:
        sys.exit(130)
    except BrokenPipeError:
        # the reader of the output is gone (e.g. `| head`): exit quietly
        os.dup2(os.open(os.devnull, os.O_WRONLY), sys.stdout.fileno())
        sys.exit(141)


if __name__ == "__main__":
    main()
