"""The arrays of a forest are the same for training and for parsing: those of
forest_model.forest_arrays and Vocab.index (from the forest of Parser.parse, as
make_forests makes them) and those that Parser.parse_tagged writes in Rust
(ForestVocab.arrays).

Run with `uv run --with pytest pytest tests/test_forest_arrays.py`.
"""

import math
from pathlib import Path

import enju_parser
import numpy as np

from enju.forest_model import Vocab, forest_arrays, forest_from_bytes
from enju.core import Options

TESTDATA = Path(__file__).resolve().parents[2] / "grammars/english/testdata"
GRAMMAR = TESTDATA.parents[0] / "grammar.toml"


def leaves(tree: str) -> list[str]:
    """The template names of a derivation (`"name"` leaves, in order)."""
    return tree.split('"')[1::2]


def sentences():
    """The words and the gold template names of each sentence of the test data."""
    blocks = (TESTDATA / "tokens.tsv").read_text().strip().split("\n\n")
    trees = (TESTDATA / "trees.txt").read_text().splitlines()
    for block, tree in zip(blocks, trees):
        # the words with the properties of the Enju output
        words = [dict(zip(("surface", "base", "pos"), line.split("\t")[:3])) for line in block.splitlines()]
        yield words, leaves(tree)


def test_forest_arrays_match():
    grammar = enju_parser.Grammar(str(GRAMMAR), templates=str(TESTDATA / "templates.tfs"))
    # no beam of the cells: parse (as for training) has none
    parser = enju_parser.Parser(grammar, **(Options(cell_beam_edges=None).parse_options()))
    data = list(sentences())
    # the candidates of a word: the gold entries of its POS in the test data
    by_pos = {}
    for words, names in data:
        for w, name in zip(words, names):
            ns = by_pos.setdefault(w["pos"], [])
            if name not in ns:
                ns.append(name)
    labels = sorted({n for ns in by_pos.values() for n in ns})
    label_index = {l: i for i, l in enumerate(labels)}
    vocab = None
    for i, (words, _) in enumerate(data):
        # in the order of the labels, as parse_tagged takes them
        cands = [sorted(by_pos[w["pos"]], key=label_index.get) for w in words]
        status, d, _ = parser.parse(words, cands)
        assert status == enju_parser.SUCCESS, (i, status)
        expected = forest_arrays(d, label_index)
        if vocab is None:  # from the first sentence only: unknown ids in the others
            vocab = Vocab().build([expected])
            forest_vocab = enju_parser.ForestVocab(grammar, labels, vocab.rules, vocab.cat_values)
        vocab.index(expected)
        logp = np.full((len(words), len(labels)), -math.inf, dtype=np.float32)
        for w, c in enumerate(cands):
            logp[w, [label_index[n] for n in c]] = 0.0
        status, arrays, _, widened = parser.parse_tagged(words, logp, [1.0], forest_vocab)
        assert status == enju_parser.SUCCESS and widened == 0, (i, status)
        got = forest_from_bytes(arrays)
        for k in ("level", "span", "edge_cat", "cat_ids", "lex", "un", "bi", "rule_ids", "roots"):
            assert np.array_equal(got[k], expected[k]), (i, k)


if __name__ == "__main__":
    test_forest_arrays_match()
    print("ok")
