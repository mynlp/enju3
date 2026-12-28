"""The training data of the models, for any grammar: sentences of words with
their gold lexical entries (the supertagger's) and with their gold
derivations (the disambiguation model's).  The two may be different
sentences.  As files, each is JSON lines, a sentence per line:

    {"words": ["Dogs", "bark"], "templates": ["N", "V_intrans"]}        (read_tagged)
    {"words": ["Dogs", "bark"], "tree": "(subj_head \\"N\\" \\"V_intrans\\")"}   (read_treebank)

Other keys of a line are kept (`extra`; e.g. the POS tags of the Enju
data, `"pos"`, for its POS classifier).  A derivation is `(rule daughter
...)` with the words' lexical entries as quoted template names (with a
backslash before a `"` or a backslash in them, see `quoted`).  A template "UNK" (an entry that is none of the grammar's) is not
learned by the supertagger.  A word is a string, or a dict of its properties
with its `surface` (and e.g. those named in `[semantics] lexical` of the
grammar); the encoder is given the surface forms as they are.  The files
are checked as they are read (a ValueError naming the file and line).
"""

import json
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field
from pathlib import Path


@dataclass
class TaggedSentence:
    """A sentence of the supertagger's training data: its words and their
    gold lexical entries (template names)."""
    words: list[str]
    templates: list[str]
    extra: dict = field(default_factory=dict)  # the other keys of its line

    def __post_init__(self):
        if len(self.words) != len(self.templates):
            raise ValueError(f"{len(self.words)} words, {len(self.templates)} templates: {self.words}")


@dataclass
class TreebankSentence:
    """A sentence of the disambiguation model's training data: its words and
    its gold derivation, `(rule daughter ...)` with the words' lexical
    entries as quoted template names."""
    words: list[str]
    tree: str
    extra: dict = field(default_factory=dict)  # the other keys of its line

    def __post_init__(self):
        try:
            leaves = tree_leaves(self.tree) if isinstance(self.tree, str) else None
        except ValueError as e:
            raise ValueError(f"the tree: {e}") from None
        if leaves is None:
            raise ValueError("the tree is not a string")
        if len(leaves) != len(self.words):
            raise ValueError(f"a tree of {len(leaves)} words for {len(self.words)} words")


def read_tagged(path: str | Path) -> list[TaggedSentence]:
    """The sentences of a JSON lines file of `{"words": [...], "templates": [...]}`."""
    out = []
    for n, d in _json_lines(path, ("words", "templates")):
        _check_words(path, n, d["words"])
        ts = d["templates"]
        if not isinstance(ts, list) or not all(isinstance(t, str) for t in ts):
            raise ValueError(f"{path}:{n}: the templates are not a list of strings")
        if len(ts) != len(d["words"]):
            raise ValueError(f"{path}:{n}: {len(d['words'])} words, {len(ts)} templates")
        out.append(TaggedSentence(d.pop("words"), d.pop("templates"), d))
    return out


def read_treebank(path: str | Path) -> list[TreebankSentence]:
    """The sentences of a JSON lines file of `{"words": [...], "tree": "..."}`."""
    out = []
    for n, d in _json_lines(path, ("words", "tree")):
        _check_words(path, n, d["words"])
        if not d["words"]:
            raise ValueError(f"{path}:{n}: no words")
        if not d["tree"]:
            raise ValueError(f"{path}:{n}: no tree")
        try:
            out.append(TreebankSentence(d.pop("words"), d.pop("tree"), d))
        except ValueError as e:
            raise ValueError(f"{path}:{n}: {e}") from None
    return out


def quoted(template: str) -> str:
    """A template name in a derivation: quoted, with a backslash before a
    `"` or a backslash (as the parser reads it)."""
    return '"' + template.replace("\\", "\\\\").replace('"', '\\"') + '"'


def _space(c: str) -> bool:
    """A space between the tokens of a derivation, as for the parser (Rust's
    char::is_whitespace, which Python's str.isspace is but for U+001C to
    U+001F)."""
    return c.isspace() and c not in "\x1c\x1d\x1e\x1f"


def tree_leaves(tree: str) -> list[str]:
    """The template names of the words of a derivation `(rule daughter
    ...)`, left to right; ValueError if it is not one (as the parser reads
    it: a quoted name, with a backslash before a quote or a backslash in
    it)."""
    tokens, k = [], 0
    while k < len(tree):
        c = tree[k]
        if _space(c):
            k += 1
        elif c in "()":
            tokens.append(c)
            k += 1
        elif c == '"':
            name, k = [], k + 1
            while k < len(tree) and tree[k] != '"':
                if tree[k] == "\\":
                    k += 1
                if k < len(tree):
                    name.append(tree[k])
                k += 1
            if k >= len(tree):
                raise ValueError("unterminated string")
            tokens.append(("str", "".join(name)))
            k += 1
        else:
            start = k
            while k < len(tree) and not _space(tree[k]) and tree[k] not in '()"':
                k += 1
            tokens.append(("atom", tree[start:k]))
    leaves, pos = [], 0

    def node():
        nonlocal pos
        t = tokens[pos] if pos < len(tokens) else None
        pos += 1
        if isinstance(t, tuple) and t[0] == "str":
            leaves.append(t[1])
        elif t == "(":
            if pos >= len(tokens) or not (isinstance(tokens[pos], tuple) and tokens[pos][0] == "atom"):
                raise ValueError("expected a rule name")
            pos += 1
            while pos < len(tokens) and tokens[pos] != ")":
                node()
            if pos >= len(tokens):
                raise ValueError("unbalanced parentheses")
            pos += 1
        else:
            raise ValueError("expected a tree")

    node()
    if pos < len(tokens):
        raise ValueError("trailing input after the tree")
    return leaves


def write_tagged(path: str | Path, sentences: Iterable[TaggedSentence]):
    _write_json_lines(path, ({"words": s.words, "templates": s.templates, **s.extra} for s in sentences))


def write_treebank(path: str | Path, sentences: Iterable[TreebankSentence]):
    _write_json_lines(path, ({"words": s.words, "tree": s.tree, **s.extra} for s in sentences))


def _check_words(path, n: int, words):
    if not isinstance(words, list) or not all(
            isinstance(w, str) or isinstance(w, dict) and isinstance(w.get("surface"), str) for w in words):
        raise ValueError(f"{path}:{n}: the words are not a list of strings (or of dicts with a `surface`)")


def _json_lines(path: str | Path, keys: tuple[str, ...]) -> list[tuple[int, dict]]:
    """The objects of the lines of a file, with their line numbers."""
    out = []
    with open(path, "rb") as f:
        for n, data in enumerate(f, 1):
            try:
                line = data.decode("utf-8")
            except UnicodeDecodeError as e:
                raise ValueError(f"{path}:{n}: not UTF-8: {e.reason}") from None
            if n == 1:
                line = line.removeprefix("\ufeff")
            if not line.strip():
                continue
            try:
                d = json.loads(line)
            except json.JSONDecodeError as e:
                raise ValueError(f"{path}:{n}: {e}") from None
            missing = [k for k in keys if not isinstance(d, dict) or k not in d]
            if missing:
                raise ValueError(f"{path}:{n}: no {', '.join(missing)}")
            out.append((n, d))
    return out


def _write_json_lines(path: str | Path, items: Iterable[dict]):
    with open(path, "w", encoding="utf-8") as f:
        f.writelines(json.dumps(d, ensure_ascii=False) + "\n" for d in items)


def check_output_file(out: str | Path, inputs: Iterable[str | Path] = ()) -> Path:
    """An error if the file `out` is one of the files `inputs`."""
    out = Path(out)
    for p in inputs:
        if out.exists() and Path(p).exists() and out.samefile(p):
            raise ValueError(f"{out}: an input ({p})")
    return out


def length_batches(indices: Iterable[int], length: Callable[[int], int], size: int) -> list[list[int]]:
    """The indices in batches of `size` of similar lengths (less padding),
    the shortest first."""
    order = sorted(indices, key=length)
    return [order[k:k + size] for k in range(0, len(order), size)]
