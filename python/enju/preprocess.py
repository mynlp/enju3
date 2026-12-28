"""Preprocessing of running text for the Enju pipeline: sentence splitting
and tokenization in the Penn Treebank style.

- Sentences: NLTK's Punkt with the parameters in punkt.json (abbreviations,
  collocations and sentence starters, learned from the WSJ sections 02-21 by
  `train_punkt`; see `enju train-punkt`) and the abbreviations of
  ABBREVIATIONS, a line break also ending a sentence; or one sentence (or one
  tokenized sentence) per line.
- Words: NLTK's Treebank tokenizer (NLTKWordTokenizer), with offsets.
- The sentence-final period (or ? !), also before closing quotes or brackets,
  is not given to the parser, as in the treebank the models are trained on.
- The Penn Treebank's tokens of quotes (`` and '') are given to the encoder
  as the character they stand for (`enju_encoder_word`), in training (the
  enju command's reading of the data) and parsing alike.  They are the only
  tokens that are not the characters of the text: brackets are themselves,
  not -LRB- and the like.
- Characters that XML does not allow (`clean`): control characters as
  spaces, the noncharacters U+FFFE and U+FFFF (and lone surrogates) as
  U+FFFD.  The zero-width no-break space (a byte order mark inside the text,
  e.g. of files joined) and the zero-width space separate words: they are
  taken as spaces.
"""

import json
import re
from dataclasses import dataclass
from pathlib import Path

import nltk
from nltk.tokenize import NLTKWordTokenizer
from nltk.tokenize.punkt import PunktParameters, PunktSentenceTokenizer, PunktTrainer
from nltk.tokenize.treebank import TreebankWordDetokenizer

FINAL = {".", "?", "!"}

# The Penn Treebank's tokens that a pretrained encoder knows better as the
# character they stand for.
_ENCODER_WORDS = {"``": '"', "''": '"'}


def enju_encoder_word(surface: str) -> str:
    """The form of a Penn Treebank token given to the encoder."""
    return _ENCODER_WORDS.get(surface, surface)


CLOSING = {"''", "'", ")", "]", "}"}


@dataclass
class Token:
    surface: str  # in the Penn Treebank convention (`` and '' for quotes)
    start: int  # character offsets in the text
    end: int


@dataclass
class Sentence:
    start: int
    end: int
    tokens: list[Token]  # the words given to the parser


# Characters that XML 1.0 does not allow, replaced by characters of the same
# length in UTF-8, so that the offsets of the text stay the same: the
# control characters but tab, line feed and carriage return (and DEL) by a
# space; U+FFFE, U+FFFF and lone surrogates by U+FFFD.
_CONTROL = re.compile("[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]")
_NONCHARACTER = re.compile("[\ufffe\uffff\ud800-\udfff]")
# the zero-width (no-break) spaces, by the en space (also of 3 bytes)
_ZERO_WIDTH = re.compile("[\ufeff\u200b]")


def clean(text: str) -> str:
    """The text without characters that XML does not allow, and with
    zero-width spaces as spaces (see above)."""
    return _ZERO_WIDTH.sub("\u2002", _NONCHARACTER.sub("\ufffd", _CONTROL.sub(" ", text)))


PUNKT = Path(__file__).with_name("punkt.json")
# Abbreviations that the WSJ text does not teach Punkt (rare there, or always
# before a capitalized word), besides those learned: months, weekdays,
# titles and others that are hardly ever words ending a sentence (not "no",
# "sun" or "ft").
ABBREVIATIONS = ["jan", "mar", "apr", "jun", "jul", "sep", "dec", "tue", "tues", "thu", "thur", "thurs",
                 "fri", "prof", "sen", "rep", "sgt", "capt", "cmdr", "e.g", "fig", "figs", "vol", "eq",
                 "eqs", "approx", "dept", "univ", "assn", "ave", "blvd", "mt"]


def train_punkt(text: str) -> dict:
    """Punkt's parameters learned from running text (unsupervised): its
    abbreviations, collocations and sentence starters, as JSON.  Not the
    orthographic context of the words, which does not help (and is large)."""
    trainer = PunktTrainer()
    trainer.train(text, finalize=True)
    p = trainer.get_params()
    return {"abbrev_types": sorted(p.abbrev_types), "collocations": sorted(map(list, p.collocations)),
            "sent_starters": sorted(p.sent_starters)}


def punkt(params: dict) -> PunktSentenceTokenizer:
    """Punkt with parameters of `train_punkt`, and ABBREVIATIONS."""
    p = PunktParameters()
    p.abbrev_types = set(params["abbrev_types"]) | set(ABBREVIATIONS)
    p.collocations = set(map(tuple, params["collocations"]))
    p.sent_starters = set(params["sent_starters"])
    return PunktSentenceTokenizer(p)


# NLTK (from 3.10) stops a regular expression's match after 5 seconds, as a
# defence against patterns that backtrack exponentially; those of Punkt and
# the tokenizer are fixed and linear, but take longer on a long line (a
# process-wide setting).
if hasattr(nltk, "redos"):
    nltk.redos.DEFAULT_TIMEOUT = None

_splitter = punkt(json.loads(PUNKT.read_text()))
_tokenizer = NLTKWordTokenizer()
_detokenizer = TreebankWordDetokenizer()
_LINE_BREAK = re.compile(r"\r\n|\r|\n")


def lines(text: str):
    """The lines of a text with their offsets, a line break being LF, CR or
    CRLF (none after a line break at the end)."""
    pos = 0
    for m in _LINE_BREAK.finditer(text):
        yield pos, text[pos:m.start()]
        pos = m.end()
    if pos < len(text):
        yield pos, text[pos:]


def sentences(text: str) -> list[Sentence]:
    """Sentences of running text, by Punkt in each line."""
    out = []
    for pos, line in lines(text):
        for s, e in _splitter.span_tokenize(line):
            piece = line[s:e]
            if not piece.strip():
                continue
            start = pos + s + len(piece) - len(piece.lstrip())
            end = pos + s + len(piece.rstrip())
            out.append(Sentence(start, end, drop_final(tokenize(text[start:end], start))))
    return out


def detokenize(words: list[str]) -> str:
    """A tokenized sentence (Penn Treebank style) as running text, e.g. for
    `train_punkt`."""
    text = _detokenizer.detokenize(words)
    return text.replace("``", '"').replace("''", '"')


def line_sentences(text: str) -> list[Sentence]:
    """One sentence per line."""
    out = []
    for pos, line in lines(text):
        stripped = line.rstrip()
        out.append(Sentence(pos, pos + len(stripped), drop_final(tokenize(stripped, pos))))
    return out


def token_sentences(text: str) -> list[Sentence]:
    """One tokenized sentence per line, words separated by spaces."""
    out = []
    for pos, line in lines(text):
        tokens = [Token(m.group(), pos + m.start(), pos + m.end()) for m in re.finditer(r"\S+", line)]
        out.append(Sentence(pos, pos + len(line.rstrip()), drop_final(tokens)))
    return out


def word_sentences(sents: list[list[str]]) -> tuple[str, list[Sentence]]:
    """Sentences given as lists of words, taken as they are (but `clean`;
    empty words, or of spaces only, left out; an empty sentence is an empty
    line): their text, the words joined with spaces and a sentence per line,
    and the sentences in it."""
    if isinstance(sents, str):
        raise TypeError("sentences: a list of sentences, each a list of words")
    lines, out, pos = [], [], 0
    for words in sents:
        if not isinstance(words, str):
            words = list(words)
        if isinstance(words, str) or not all(isinstance(w, str) for w in words):
            raise TypeError(f"sentence {len(out)}: not a list of words (strings)")
        tokens, line = [], []
        for w in words:
            w = clean(w)
            if not w.strip():
                continue
            if line:
                pos += 1
            tokens.append(Token(w, pos, pos + len(w)))
            line.append(w)
            pos += len(w)
        line = " ".join(line)
        out.append(Sentence(pos - len(line), pos, drop_final(tokens)))
        lines.append(line)
        pos += 1
    return "\n".join(lines), out


def tokenize(text: str, offset: int = 0) -> list[Token]:
    words = _tokenizer.tokenize(text)
    spans = list(_tokenizer.span_tokenize(text))
    assert len(words) == len(spans), (text, words, spans)
    return [Token(w, offset + s, offset + e) for w, (s, e) in zip(words, spans)]


def drop_final(tokens: list[Token]) -> list[Token]:
    """Without the sentence-final period (or ? !), also before closing quotes."""
    i = len(tokens) - 1
    while i >= 0 and tokens[i].surface in CLOSING:
        i -= 1
    if i > 0 and tokens[i].surface in FINAL:
        return tokens[:i] + tokens[i + 1:]
    return tokens
