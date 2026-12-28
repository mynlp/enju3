"""The output of the Enju grammar (enju_parser.enju): the grammar with its
output, and the signs of a parse copied into a workspace
(EnjuOutput.write(..., workspace=...)): one node per phrase of the output,
over the grammar's types.

Run with `uv run --with pytest pytest tests/test_signs.py`.
"""

import re
from pathlib import Path

import enju_parser
import pytest
from enju_parser.enju import EnjuGrammar, EnjuOutput
from test_forest_arrays import GRAMMAR, TESTDATA, sentences

from enju.core import Options

TOY = Path(__file__).parent / "data/toy/grammar.toml"


def test_the_enju_grammar_has_an_output():
    grammar = EnjuGrammar(str(GRAMMAR), templates=str(TESTDATA / "templates.tfs"))
    assert isinstance(grammar, enju_parser.Grammar)
    EnjuOutput(grammar)
    with pytest.raises(TypeError):  # a grammar without its output
        EnjuOutput(enju_parser.Grammar(str(GRAMMAR), templates=str(TESTDATA / "templates.tfs")))
    with pytest.raises(ValueError, match=r"no \[output\]"):
        EnjuGrammar(str(TOY))


def test_signs_in_a_workspace():
    grammar = EnjuGrammar(str(GRAMMAR), templates=str(TESTDATA / "templates.tfs"))
    parser = enju_parser.Parser(grammar, **Options().parse_options())
    output = EnjuOutput(grammar)
    ws = enju_parser.Workspace(grammar.type_system)  # the same types, loaded apart
    words, names = next(sentences())
    status, d, parsed = parser.parse(words, [[n] for n in names])
    assert status == enju_parser.SUCCESS
    kinds = [link[1] for link in d["links"]]
    scores = [[0.0] * kinds.count(k) for k in "LUB"]
    text = " ".join(w["surface"] for w in words)
    spans, start = [], 0
    for w in (w["surface"] for w in words):
        spans.append((start, start + len(w)))
        start += len(w) + 1
    status, outs, _ = output.write(parser, parsed, *scores, text, spans, 0)
    assert outs[0]["sign_nodes"] is None  # none unless asked for
    status, outs, _ = output.write(parser, parsed, *scores, text, spans, 0, workspace=ws)
    nodes = outs[0]["sign_nodes"]
    assert sorted(nodes) == sorted(re.findall(r'<cons id="(c\d+)"', outs[0]["xml"]))
    for s in nodes.values():
        assert s.workspace is ws and s.is_subtype("hpsg_sign")
    # the root's sign, with its daughters
    root = nodes[re.search(r'<cons id="(c\d+)"', outs[0]["xml"]).group(1)]
    dtrs = dict(root.features()).get("DTRS")
    assert dtrs is not None and dtrs.features()


if __name__ == "__main__":
    test_the_enju_grammar_has_an_output()
    test_signs_in_a_workspace()
    print("ok")
