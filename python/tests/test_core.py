"""Training and parsing with a grammar that is not the Enju grammar
(enju.core): a small grammar (tests/data/toy: its own types, rules and
templates, and a word property `lemma` in its semantics), a treebank of 16
sentences and a tiny encoder made here (a randomly initialized BERT over the
treebank's words), through the supertagger, the forests, the disambiguation
model and the analysis into derivations with their signs.

Run with `uv run --with pytest pytest tests/test_core.py`.
"""

import argparse
import json
import shutil
from pathlib import Path

import enju_parser
import pytest
import torch
from tokenizers import Tokenizer, models, pre_tokenizers, processors
from transformers import BertConfig, BertModel, PreTrainedTokenizerFast

from enju.config import ForestsConfig, SupertaggerConfig, from_arguments, load_config
from enju.core import (Analyzer, Options, TaggedSentence, TreebankSentence, make_forests, read_tagged,
                       read_treebank, train_forest_model, train_supertagger, tree_leaves, write_tagged,
                       write_treebank)
from enju.data import check_output_file

TOY = Path(__file__).resolve().parent / "data/toy"


def leaves(tree: str) -> list[str]:
    return tree.split('"')[1::2]


def tiny_encoder(path: Path, words: set[str]) -> Path:
    """A randomly initialized BERT of one small layer, with a tokenizer whose
    vocabulary is `words` (word-level)."""
    specials = ["[PAD]", "[UNK]", "[CLS]", "[SEP]", "[MASK]"]
    vocab = {w: i for i, w in enumerate(specials + sorted(words))}
    t = Tokenizer(models.WordLevel(vocab, unk_token="[UNK]"))
    t.pre_tokenizer = pre_tokenizers.WhitespaceSplit()
    t.post_processor = processors.TemplateProcessing(single="[CLS] $A [SEP]",
                                                     special_tokens=[("[CLS]", 2), ("[SEP]", 3)])
    PreTrainedTokenizerFast(tokenizer_object=t, unk_token="[UNK]", pad_token="[PAD]", cls_token="[CLS]",
                            sep_token="[SEP]", mask_token="[MASK]").save_pretrained(path)
    torch.manual_seed(0)
    config = BertConfig(vocab_size=len(vocab), hidden_size=32, num_hidden_layers=1, num_attention_heads=2,
                        intermediate_size=64, max_position_embeddings=64)
    BertModel(config).save_pretrained(path)
    return path


@pytest.fixture(scope="module")
def trained(tmp_path_factory):
    """The models trained on the treebank: (directory, its sentences)."""
    d = tmp_path_factory.mktemp("core")
    grammar = enju_parser.save_grammar(TOY / "grammar.toml", d / "grammar")  # its own copy
    treebank = read_treebank(TOY / "treebank.jsonl")
    # the training data as files of both kinds, read back
    write_tagged(d / "tagged.jsonl", [TaggedSentence(s.words, leaves(s.tree)) for s in treebank])
    write_treebank(d / "treebank.jsonl", treebank)
    tagged = read_tagged(d / "tagged.jsonl")
    assert read_treebank(d / "treebank.jsonl") == treebank
    encoder = tiny_encoder(d / "encoder", {w for s in treebank for w in s.words})
    # the settings as a configuration, and as arguments
    config = SupertaggerConfig(encoder=str(encoder), epochs=30, batch_size=4, lr=1e-3, head_lr=1e-2)
    train_supertagger(tagged, tagged, d / "tagger", config, device="cpu", log_every=1000)
    make_forests(grammar, d / "tagger", treebank, d / "train.pt", device="cpu")
    make_forests(grammar, d / "tagger", treebank, d / "dev.pt", ForestsConfig(beta=0.01, add_gold=False),
                 device="cpu")
    train_forest_model([d / "train.pt"], [d / "dev.pt"], d / "model", grammar=grammar, epochs=30,
                       batch_size=4, hidden=32, device="cpu")
    assert json.loads((d / "model/train_config.json").read_text())["hidden"] == 32
    assert json.loads((d / "tagger/train_config.json").read_text())["log_every"] == 1000
    return d, treebank


def lemmas(words: list[str]) -> list[dict]:
    return [{"surface": w, "lemma": w.lower()} for w in words]


def test_forests_have_the_gold_derivations(trained):
    d, treebank = trained
    forests = torch.load(d / "train.pt", weights_only=False)["forests"]
    assert len(forests) == len(treebank)
    assert all(f.get("gold") is not None for f in forests)


def test_analysis(trained):
    d, treebank = trained
    # every lexical entry kept: every sentence has a parse
    a = Analyzer(d / "model", d / "tagger", device="cpu", options=Options(betas=(1e-9,), nbest=3))
    ws = enju_parser.Workspace(a.grammar)
    results = a.analyze([lemmas(s.words) for s in treebank], ws)
    assert [r.status for r in results] == [enju_parser.SUCCESS] * len(treebank)
    correct = 0
    for r, s in zip(results, treebank):
        assert 1 <= len(r.parses) <= 3
        assert [p.score for p in r.parses] == sorted((p.score for p in r.parses), reverse=True)
        best = r.parses[0]
        correct += best.tree == s.tree
        assert len(leaves(best.tree)) == len(s.words)
        # the nodes in pre-order, the root first, with their signs
        root = best.nodes[0]
        assert (root.start, root.end, root.lexical) == (0, len(s.words), False)
        assert best.sign.is_subtype("sign") and best.sign.get("CAT").type == "v"
        words = [n for n in best.nodes if n.lexical]
        assert [n.name for n in words] == leaves(best.tree)
        assert [(n.start, n.end) for n in words] == [(i, i + 1) for i in range(len(s.words))]
        for n, w in zip(words, s.words):
            assert json.loads(str(n.sign.get("SEM\\PRED"))) == w.lower()
            assert json.loads(str(n.sign.get("ORTH"))) == w
    # trained on these sentences, the model gets most of them right
    assert correct >= len(treebank) * 3 // 4, correct
    # the subject is the first argument of the verb
    r = a.analyze([lemmas(["Mary", "saw", "John"])], ws)[0]
    sem = r.parses[0].sign.get("SEM")
    assert json.loads(str(sem.get("PRED"))) == "saw"
    assert json.loads(str(sem.get("ARG1\\PRED"))) == "mary"
    assert json.loads(str(sem.get("ARG2\\PRED"))) == "john"


def test_unparsed_sentences_and_errors(trained):
    d, _ = trained
    a = Analyzer(d / "model", d / "tagger", device="cpu", options=Options(betas=(1e-9,), fragments=False))
    # (a word alone is not a sentence of the grammar)
    r = a.analyze([[], lemmas(["dog"])])
    assert [x.status for x in r] == [enju_parser.EMPTY_LINE, "no successful parse"]
    assert [x.parses for x in r] == [[], []]
    # a fragmental parse: its derivations, left to right
    a = Analyzer(d / "model", d / "tagger", device="cpu", options=Options(betas=(1e-9,)))
    r = a.analyze([lemmas(["dog"])])[0]
    assert r.status == enju_parser.FRAGMENTAL
    (f,) = r.parses[0].derivations
    # (the word alone, or the bare NP of it: by the model's scores)
    assert (f.start, f.end, [n.lexical for n in f.nodes][-1]) == (0, 1, True)
    assert json.loads(str(f.sign.get("SEM\\PRED"))) == "dog"
    # the grammar's semantics needs the lemma of each word
    with pytest.raises(RuntimeError, match="lemma"):
        a.analyze([["John", "sleeps"]])
    with pytest.raises(ValueError):
        a.analyze([[{"lemma": "john"}]])


def test_reading_the_training_data(tmp_path):
    p = tmp_path / "bad.jsonl"
    p.write_text('{"words": ["a"]}\n')
    with pytest.raises(ValueError, match="bad.jsonl:1: no templates"):
        read_tagged(p)
    with pytest.raises(ValueError):
        TaggedSentence(["a", "b"], ["X"])
    p.write_text('{"words": ["a"], "tree": "\\"X\\""}\n\n')
    assert read_treebank(p) == [TreebankSentence(["a"], '"X"')]
    # other keys are kept
    p.write_text('{"words": ["a"], "templates": ["X"], "pos": ["NN"]}\n')
    assert read_tagged(p) == [TaggedSentence(["a"], ["X"], {"pos": ["NN"]})]

    # checked as they are read: the file and line of an error
    for line, message in [('{"words": ["a", "b"], "templates": ["X"]}', "1: 2 words, 1 templates"),
                          ('{"words": [1], "templates": ["X"]}', "1: the words are not"),
                          ('{"words": ["a"], "templates": [null]}', "1: the templates are not")]:
        p.write_text(line + "\n")
        with pytest.raises(ValueError, match="bad.jsonl:" + message):
            read_tagged(p)
    p.write_bytes(b'\n{"words": ["\xff"], "templates": ["X"]}\n')
    with pytest.raises(ValueError, match="bad.jsonl:2: not UTF-8"):
        read_tagged(p)
    for tree, message in [('(r "X"', "the tree: unbalanced"), ('(r "X" "Y")', "a tree of 2 words for 1"),
                          ("(r X)", "the tree: expected a tree")]:
        p.write_text(json.dumps({"words": ["a"], "tree": tree}) + "\n")
        with pytest.raises(ValueError, match="bad.jsonl:1: " + message):
            read_treebank(p)
    # a word as a dict of its properties
    p.write_text('{"words": [{"surface": "a", "lemma": "a"}], "tree": "(r \\"X\\")"}\n')
    assert read_treebank(p)[0].words == [{"surface": "a", "lemma": "a"}]
    assert tree_leaves('(r "X" (s "Y\\"Z"))') == ["X", 'Y"Z']


def test_settings_checked(tmp_path):
    for kw in [{"epochs": 0}, {"lr": float("nan")}, {"epochs": True}, {"eval_betas": (0.1, 0)},
               {"dropout": 1.0}, {"max_subwords": 0}]:
        with pytest.raises(ValueError):
            SupertaggerConfig(**kw)
    with pytest.raises(ValueError, match="beta"):
        ForestsConfig(beta=0)
    with pytest.raises(ValueError, match="max_memory"):
        ForestsConfig(max_memory=16)
    assert SupertaggerConfig(lr=1).lr == 1.0 and SupertaggerConfig(eval_betas=[1]).eval_betas == (1.0,)
    p = tmp_path / "c.toml"
    p.write_text("[pos]\nepochs = 2\n[supertagger]\nepochs = true\n")
    with pytest.raises(ValueError, match="c.toml: .*epochs: an int"):
        from_arguments(argparse.Namespace(config=p), SupertaggerConfig, "supertagger")
    p.write_text("[supertagger]\nepochs = 2\n")
    assert from_arguments(argparse.Namespace(config=p, epochs=3), SupertaggerConfig, "supertagger").epochs == 3
    p.write_text("[supertagger]\nepoch = 2\n")
    with pytest.raises(ValueError, match="unknown settings epoch"):
        load_config(p)
    p.write_text("[pos]\nepochs = 2\n")
    assert load_config(p) == {"pos": {"epochs": 2}}
    p.write_text("[pos\n")
    with pytest.raises(ValueError, match="c.toml: "):
        load_config(p)


def test_training_checks(trained, tmp_path):
    d, treebank = trained
    tagged = read_tagged(d / "tagged.jsonl")
    config = SupertaggerConfig(encoder=str(d / "encoder"), epochs=1)
    with pytest.raises(ValueError, match="no labelled words"):
        train_supertagger([TaggedSentence(["a"], ["UNK"])], tagged, tmp_path / "t", config)
    with pytest.raises(ValueError, match="no words in the development data"):
        train_supertagger(tagged, [], tmp_path / "t", config)
    # the forests are of the model's supertagger, and record it
    forests = torch.load(d / "dev.pt", weights_only=False)
    assert Path(forests["tagger"]).is_absolute() and forests["config"]["beta"] == 0.01
    other = dict(forests, labels_digest="0" * 40)
    torch.save(other, tmp_path / "other.pt")
    with pytest.raises(ValueError, match="another supertagger"):
        train_forest_model([d / "train.pt"], [tmp_path / "other.pt"], tmp_path / "m", device="cpu")
    with pytest.raises(ValueError, match="not a (.complete. )?file of forests"):
        train_forest_model([d / "train.pt"], [d / "tagged.jsonl"], tmp_path / "m", device="cpu")
    with pytest.raises(ValueError, match="not a supertagger|a disambiguation model"):
        make_forests(d / "grammar/grammar.toml", d / "model", treebank, tmp_path / "f.pt")
    with pytest.raises(ValueError, match="a tree of 2 words for 1"):
        TreebankSentence(["a"], '(r "X" "Y")')
    # a sentence longer than the encoder's input (64 positions) has no forest
    long = TreebankSentence(["John"] * 70, "(r " + ' "NP"' * 70 + ")")
    data = make_forests(d / "grammar/grammar.toml", d / "tagger", [long, treebank[0]], tmp_path / "f.pt",
                        device="cpu")
    assert "level" not in data[0] and "level" in data[1] and data[0]["vectors"].shape[0] == 70


def test_output_directories(trained, tmp_path):
    d, treebank = trained
    tagged = read_tagged(d / "tagged.jsonl")
    t = tmp_path / "t"
    shutil.copytree(d / "tagger", t)
    shutil.copytree(t / "epoch-1", t / "epoch-50")
    (t / "epoch-7x").mkdir()
    # the epochs of the earlier training removed, nothing else
    train_supertagger(tagged, tagged, t, encoder=str(d / "encoder"), epochs=1, device="cpu")
    assert sorted(p.name for p in t.glob("epoch-*")) == ["epoch-1", "epoch-7x"]
    # not a model of the other kind
    with pytest.raises(ValueError, match="a disambiguation model, not a supertagger"):
        train_supertagger(tagged, tagged, d / "model", encoder=str(d / "encoder"))
    with pytest.raises(ValueError, match="a supertagger, not a disambiguation model"):
        train_forest_model([d / "train.pt"], [d / "dev.pt"], d / "tagger", device="cpu")
    # the forests' supertagger is not overwritten by a model's own
    m = tmp_path / "m"
    shutil.copytree(d / "tagger", m / "tagger")
    make_forests(d / "grammar/grammar.toml", m / "tagger", treebank[:4], tmp_path / "f.pt", device="cpu")
    with pytest.raises(ValueError, match="the supertagger of the forests"):
        train_forest_model([tmp_path / "f.pt"], [tmp_path / "f.pt"], m, finetune=True, device="cpu")
    # the output is not an input
    with pytest.raises(ValueError, match="an input"):
        check_output_file(tmp_path / "f.pt", [tmp_path / "f.pt"])


if __name__ == "__main__":
    raise SystemExit(pytest.main([__file__, "-q"]))
