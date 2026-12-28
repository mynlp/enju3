"""The pipeline (enju.pipeline) on the test data, with a stand-in for the
supertagger and the disambiguation model (which need training): the
supertagger gives the gold lexical entries of the test data's sentences the
best scores, and the model scores every link 0.  This tests the pipeline
around them: the threads, the order of the results, the byte offsets, the
sentences that are not parsed, the options.

Run with `uv run --with pytest pytest tests/test_pipeline.py`.
"""

import re
from pathlib import Path

import enju_parser
import pytest
import torch

import enju.core as core_module
import enju.pipeline as pipeline_module
from enju.forest_model import KINDS, LINK_ARRAYS, Vocab
from enju.pipeline import EnjuOptions, EnjuPipeline
from enju.preprocess import enju_encoder_word

TESTDATA = Path(__file__).resolve().parents[2] / "grammars/english/testdata"
GRAMMAR = TESTDATA.parents[0] / "grammar.toml"


def _testdata():
    """The words, POS tags and gold template names of each sentence."""
    blocks = (TESTDATA / "tokens.tsv").read_text().strip().split("\n\n")
    trees = (TESTDATA / "trees.txt").read_text().splitlines()
    for block, tree in zip(blocks, trees):
        rows = [line.split("\t") for line in block.splitlines()]
        yield [r[0] for r in rows], [r[2] for r in rows], tree.split('"')[1::2]


class FakeTagger:
    """Scores of the lexical entries: log p 0 for the gold entry of a word
    of a test sentence, -3 for the other entries of words with its POS tag,
    -100 for the rest; a word of another sentence is a noun.  A sentence of
    more than `max_words` words does not fit in the encoder.  The POS tags
    are given in place of the result of the POS classifier (FakePos)."""

    def __init__(self, labels: list[str], max_words: int = 1000):
        self.labels, self.max_words = labels, max_words
        index = {name: i for i, name in enumerate(labels)}
        self.gold, self.by_pos = {}, {}
        for words, pos, names in _testdata():
            ids = [index[n] for n in names]
            self.gold[tuple(enju_encoder_word(w) for w in words)] = (pos, ids)
            for p, i in zip(pos, ids):
                self.by_pos.setdefault(p, set()).add(i)

    def tag_start(self, sents, device, extra=None):
        return sents

    def tag_end(self, sents):
        return [self._tag(s) if len(s) <= self.max_words else None for s in sents]

    def _tag(self, words):
        pos, gold = self.gold.get(tuple(words), (["NN"] * len(words), [None] * len(words)))
        logp = torch.full((len(words), len(self.labels)), -100.0)
        for w, (p, g) in enumerate(zip(pos, gold)):
            logp[w, list(self.by_pos[p])] = -3.0
            if g is not None:
                logp[w, g] = 0.0
            else:
                logp[w] -= logp[w].max()
        return torch.zeros(len(words), 4), logp, pos


class FakePos:
    """The POS classifier: the tags of FakeTagger as they are."""

    def predict(self, h):
        raise AssertionError("not called by FakeTagger")

    def tags(self, pos):
        return pos

    def to(self, device):
        return self

    def eval(self):
        return self


class FakeModel:
    def __init__(self, tagger):
        self.tagger, self.vocab = tagger, Vocab()

    def to(self, device):
        return self

    def eval(self):
        return self


@pytest.fixture
def make_pipeline(monkeypatch, tmp_path):
    """Pipelines over the grammar with the test data's templates and the
    stand-ins (`make_pipeline(options, max_words=...)`), closed at the end."""
    text = GRAMMAR.read_text()
    text = re.sub(r'^(types|rules) = "(.*)"', lambda m: f'{m[1]} = "{GRAMMAR.parent / m[2]}"', text,
                  flags=re.MULTILINE)
    grammar = tmp_path / "grammar.toml"
    grammar.write_text(f'templates = "{TESTDATA / "templates.tfs"}"\n' + text)
    labels = enju_parser.Grammar(str(grammar)).template_names()
    monkeypatch.setattr(pipeline_module, "forest_scores", lambda model, forests, device: [
        {k: torch.zeros(len(f[LINK_ARRAYS[k]])) for k in KINDS} for f in forests])
    monkeypatch.setattr(pipeline_module.EnjuPosClassifier, "load", staticmethod(lambda path: FakePos()))
    made = []

    def make(options=None, max_words=1000):
        tagger = FakeTagger(labels, max_words)
        monkeypatch.setattr(core_module.ForestModel, "load", staticmethod(lambda path: FakeModel(tagger)))
        p = EnjuPipeline(tmp_path, None, grammar, "cpu", options)
        made.append(p)
        return p

    yield make
    for p in made:
        p.close()


SENTENCES = (TESTDATA / "sentences.txt").read_text()


def outputs(results):
    return [(r.status, r.start, r.end, [(p.xml, p.so, p.dep) for p in r.parses]) for r in results]


def test_the_gold_parses(make_pipeline):
    p = make_pipeline(EnjuOptions(threads=0))
    results = p.parse_text(SENTENCES, one_per_line=True)
    assert len(results) == len(SENTENCES.splitlines())
    assert all(r.status == enju_parser.SUCCESS for r in results)
    assert [w.base for w in results[1].words] == ["the", "dog", "chase", "a", "cat"]
    assert p.stats["sentences"] == p.stats["parsed"] == len(results)


def test_the_default_options(make_pipeline):
    p = make_pipeline()
    assert p.options == EnjuOptions()
    assert p.parse_text("John runs.")[0].status == enju_parser.SUCCESS


def test_threads_give_the_same_results(make_pipeline):
    """In order, whatever the threads, the batches and the windows."""
    expected = outputs(make_pipeline(EnjuOptions(threads=0)).parse_text(SENTENCES, one_per_line=True))
    for threads, batch_size, window in [(2, 32, 1024), (2, 3, 5), (3, 1, 2)]:
        p = make_pipeline(EnjuOptions(threads=threads, sort_window=window))
        assert outputs(p.parse_text(SENTENCES, one_per_line=True, batch_size=batch_size)) == expected


def test_byte_offsets_and_unparsed_sentences(make_pipeline):
    """The offsets of the stand-off output are bytes of the input (with
    characters of several bytes before and in the sentences); an empty line
    and a sentence too long for the supertagger are not parsed, in their
    place: the latter's status is TEXT_TOO_LONG, or the parser's TOO_LONG if
    it has more words than the parser takes."""
    lines = ["John runs", "", "Zoë wants to léave", "The dog chased a cat", "a b c d e f g h i j"]
    text = "\n".join(lines) + "\n"
    for threads in (0, 2):
        p = make_pipeline(EnjuOptions(threads=threads), max_words=8)
        results = p.parse_text(text, one_per_line=True)
        assert [r.status for r in results] == [enju_parser.SUCCESS, enju_parser.EMPTY_LINE, results[2].status,
                                               enju_parser.SUCCESS, enju_parser.TEXT_TOO_LONG]
        assert results[1].parses[0].dep == "Empty line\n\n"
        p = make_pipeline(EnjuOptions(threads=threads, max_sentence_length=9), max_words=8)
        assert p.parse_text(lines[-1])[0].status == enju_parser.TOO_LONG
        data = text.encode()
        for r, line in zip(results, lines):
            assert text[r.start:r.end] == line
            for so in filter(None, r.parses[0].so.splitlines()):
                start, end, label = so.split("\t")[:3]
                if label.startswith("tok"):
                    token = data[int(start):int(end)].decode()
                    assert token in line.split(), (token, line)
        assert [w.surface for w in results[2].words] == ["Zoë", "wants", "to", "léave"]
        assert results[2].words[0].end - results[2].words[0].start == 3  # characters


def test_tokens_nbest_and_signs(make_pipeline):
    p = make_pipeline(EnjuOptions(threads=0, nbest=3, signs=True))
    results = p.parse_tokens([["John", "runs"], ["The", "dog", "chased", "a", "cat"]])
    for r in results:
        assert 1 <= len(r.parses) <= 3
        scores = [x.score for x in r.parses]
        assert scores == sorted(scores, reverse=True)
        assert all(x.sign is not None for x in r.parses)
    ws = enju_parser.Workspace(p.grammar)
    r = p.parse_signs("John runs", ws, one_per_line=True)
    nodes = r[0].parses[0].sign_nodes
    assert nodes and all(s.workspace is ws and s.is_subtype("hpsg_sign") for s in nodes.values())
    assert p.parse_text("John runs", one_per_line=True)[0].parses[0].sign_nodes is None


def test_options_of_the_parser(make_pipeline):
    assert EnjuOptions(max_memory=1.0, max_time=2.5).parse_options() == {
        "max_sentence_length": 200, "max_edges": 50_000, "max_memory": 2**30, "max_seconds": 2.5,
        "max_constituent_length": None, "cell_beam_edges": 8, "cell_beam_width": None}
    for bad in (EnjuOptions(max_memory=1000.0), EnjuOptions(betas=())):
        with pytest.raises(ValueError):
            make_pipeline(bad)
    # limits: the sentence is not parsed (no fragments: a failure)
    p = make_pipeline(EnjuOptions(threads=0, max_sentence_length=3, fragments=False))
    r = p.parse_text("The dog chased a cat\nJohn runs\n", one_per_line=True)
    assert [x.status for x in r] == [enju_parser.TOO_LONG, enju_parser.SUCCESS]


if __name__ == "__main__":
    raise SystemExit(pytest.main([__file__, "-q"]))
