"""Disambiguation model on a frozen supertagger: a log-linear model over
parse forests (a CRF on the packed forest) with neurally computed link scores.

The score of a derivation is the sum of the scores of its links:
  - lexical entry: a * log p(template | words) of the supertagger + b;
  - unary / binary rule: an MLP of the span vectors of the mother and the
    daughters, the categories of their edges (embeddings of the quick check
    vectors) and the rule.
Scores depend only on chart positions, edge categories and the words, so
they are local to the packed forest.  Training maximizes the probability of
the gold derivation (log Z by the inside algorithm); decoding finds the best
derivation (Viterbi).

The forests (of enju_parser.Parser.parse) are prepared as arrays with the
supertagger's word vectors (`as_arrays`, `tagged_vectors`; see
core.make_forests).  By default the
supertagger is not trained and those vectors are used; with `finetune` its
encoder and classifier are trained too (with its loss on the gold lexical
entries), and the word vectors are computed for each batch.  Everything runs
on one device.  The settings of training are config.ForestModelConfig.
"""

import json
import math
import pickle
import random
import time
import tomllib
from pathlib import Path

import numpy as np
import torch
from torch import nn

from .config import ForestModelConfig, save_config
from .data import length_batches, quoted
from .model import (
    Supertagger,
    check_output_dir,
    default_device,
    labels_digest,
    remove_epochs,
    saved_state,
)

KINDS = ("L", "U", "B")
# The array of the links of each kind (lexical, unary, binary) in a forest.
LINK_ARRAYS = {"L": "lex", "U": "un", "B": "bi"}


# ---------------------------------------------------------------------------
# Data: forests as arrays, with the word vectors


def as_arrays(d: dict, label_index: dict) -> dict:
    """A forest of enju_parser.Parser.parse (or a sentence without one: its
    `status` and `words`) as arrays (forest_arrays), without the vectors."""
    f = {"words": d["words"]}
    if d["status"] == "Success":
        f.update(forest_arrays(d, label_index))
    return f


def save_prepared(path: Path, tagger: Path, forests: list[dict], labels: list[str], config: dict | None = None):
    """Prepared forests (of `as_arrays`, with the `vectors` of `tagged_vectors`) of the
    supertagger saved in `tagger` (named in the file, with the digest of its
    `labels`, to check that the forests of training and those decoded are
    of the supertagger of the model), the input of `train`; `config`: the
    settings that made them."""
    torch.save({"tagger": str(Path(tagger).resolve()), "labels_digest": labels_digest(labels),
                "config": config, "forests": forests}, path)
    print(f"{path}: {len(forests)} sentences, {sum('level' in f for f in forests)} forests", flush=True)


@torch.no_grad()
def tagged_vectors(tagger: Supertagger, sentences, device, batch_size: int
                   ) -> tuple[list[torch.Tensor], list[np.ndarray]]:
    """For each sentence, by the supertagger (in eval mode) on batches of
    similar lengths: the log-probabilities of the labels of each word,
    (words, labels), and the word vectors (in float16)."""
    logps, vectors = [None] * len(sentences), [None] * len(sentences)
    for idx in length_batches(range(len(sentences)), lambda i: len(sentences[i]), batch_size):
        h = tagger.vectors([sentences[i] for i in idx], device)
        logp = torch.log_softmax(tagger.head(h).float(), -1).cpu()
        for b, i in enumerate(idx):
            n = len(sentences[i])
            logps[i], vectors[i] = logp[b, :n], h[b, :n].half().cpu().numpy()
    return logps, vectors


def forest_arrays(d, label_index) -> dict:
    """A forest (of enju_parser.Parser.parse) as arrays.  Links keep their order
    (mothers in topological order); `kind` and `index` give each link's kind
    and its position among the links of that kind."""
    edges = np.array(d["edges"], dtype=np.int32).reshape(-1, 3)
    n = len(edges)
    level = np.zeros(n, dtype=np.int32)
    lex, un, bi, kind, index, names, gold = [], [], [], [], [], [], set(d["gold"] or [])
    golds = {k: [] for k in KINDS}
    rules = {}
    for li, l in enumerate(d["links"]):
        m, k = l[0], l[1]
        if k == "L":
            index.append(len(lex))
            lex.append((m, edges[m, 0], label_index.get(l[2], -1)))
            names.append(l[2])
        elif k == "U":
            index.append(len(un))
            un.append((m, rules.setdefault(l[2], len(rules)), l[3]))
            level[m] = max(level[m], level[l[3]] + 1)
        else:
            index.append(len(bi))
            bi.append((m, rules.setdefault(l[2], len(rules)), l[3], l[4]))
            level[m] = max(level[m], level[l[3]] + 1, level[l[4]] + 1)
        kind.append(KINDS.index(k))
        golds[k].append(li in gold)
    arr = lambda x, w: np.array(x, dtype=np.int32).reshape(-1, w)
    return {
        "level": level, "span": edges[:, :2], "edge_cat": edges[:, 2],
        "cats": np.array(d["cats"], dtype=np.uint32),
        "lex": arr(lex, 3), "un": arr(un, 3), "bi": arr(bi, 4),
        "kind": np.array(kind, dtype=np.int8), "index": np.array(index, dtype=np.int32),
        "templates": names, "rules": list(rules),
        "gold": {k: np.array(v, dtype=bool) for k, v in golds.items()} if d["gold"] else None,
        "roots": np.array(d["roots"], dtype=np.int32),
    }


def forest_from_bytes(d) -> dict:
    """The arrays of a forest from `Parser.parse_tagged` (the bytes of
    `ForestVocab.arrays`): those of `forest_arrays` that the model needs, with
    the vocabulary ids (as `Vocab.index`); read-only."""
    a = lambda k, t: np.frombuffer(d[k], dtype=t)
    w = d["cat_width"]
    return {
        "level": a("level", "<i4"), "span": a("span", "<i4").reshape(-1, 2), "edge_cat": a("edge_cat", "<i4"),
        "cat_ids": a("cat_ids", "<i8").reshape(d["cats"], w),
        "lex": a("lex", "<i4").reshape(-1, 3), "un": a("un", "<i4").reshape(-1, 3), "bi": a("bi", "<i4").reshape(-1, 4),
        "rule_ids": a("rule_ids", "<i8"), "roots": a("roots", "<i4"), "gold": None,
    }


def read_prepared(path: Path, digest: str | None = None, model: str = "the model's") -> dict:
    """A file of prepared forests (of `save_prepared`): `tagger`,
    `labels_digest` (None in a file without it), `forests`;
    an error if the digest is not `digest` (if given; `model`: whose it is,
    in the message)."""
    try:
        d = torch.load(path, map_location="cpu", weights_only=False)
    except (FileNotFoundError, IsADirectoryError, PermissionError) as e:
        raise ValueError(f"{path}: {e.strerror}") from None
    except (OSError, pickle.UnpicklingError, RuntimeError, EOFError, ValueError, AttributeError):
        raise ValueError(f"{path}: not a (complete) file of forests (of make-forests)") from None
    if not isinstance(d, dict) or "forests" not in d or "tagger" not in d:
        raise ValueError(f"{path}: not a file of forests (of make-forests)")
    d.setdefault("labels_digest", None)
    if digest is not None and d["labels_digest"] is not None and d["labels_digest"] != digest:
        raise ValueError(f"{path}: the forests of another supertagger (other labels) than {model}: "
                         "make them again with it")
    return d


def load(paths, digest: str | None = None, model: str = "the model's") -> list[dict]:
    """The forests of the files `paths` (see `read_prepared`)."""
    out = []
    for p in paths:
        out.extend(read_prepared(p, digest, model)["forests"])
    return out


class Vocab:
    """Ids of rules and of (path, value) pairs of categories, from 1 (0:
    unknown, not of the forests the vocabulary was built from)."""

    def __init__(self, rules=None, cat_values=None):
        self.rules = rules or {}
        self.cat_values = cat_values or {}

    def build(self, forests):
        for f in forests:
            for r in f["rules"]:
                self.rules.setdefault(r, len(self.rules) + 1)
            for c in f["cats"]:
                for p, v in enumerate(c):
                    self.cat_values.setdefault(f"{p}:{v}", len(self.cat_values) + 1)
        return self

    def index(self, f):
        """Adds the vocabulary ids to a forest (once)."""
        if "cat_ids" not in f:
            f["cat_ids"] = np.array([[self.cat_values.get(f"{p}:{v}", 0) for p, v in enumerate(c)]
                                     for c in f["cats"]], dtype=np.int64)
            f["rule_ids"] = np.array([self.rules.get(r, 0) for r in f["rules"]] or [0], dtype=np.int64)

    def to_json(self):
        return {"rules": self.rules, "cat_values": self.cat_values}


def collate(forests, device, vectors=True):
    """Tensors of a batch; edges renumbered so that levels are contiguous,
    and links of each kind sorted by mother (for the inside algorithm).
    Without `vectors`, the words instead of the stored word vectors."""
    wo = np.cumsum([0] + [len(f["words"]) for f in forests])
    eo = np.cumsum([0] + [len(f["level"]) for f in forests])
    level = np.concatenate([f["level"] for f in forests])
    order = np.argsort(level, kind="stable")
    new = np.empty_like(order)
    new[order] = np.arange(len(order))
    span = np.concatenate([f["span"] + wo[b] for b, f in enumerate(forests)])[order]
    cats = np.concatenate([f["cat_ids"][f["edge_cat"]] for f in forests])[order]

    def links(k):
        parts = []
        for b, f in enumerate(forests):
            a = f[LINK_ARRAYS[k]].astype(np.int64).copy()
            if len(a) == 0:
                continue
            a[:, 0] = new[a[:, 0] + eo[b]]
            if k == "L":
                a[:, 1] += wo[b]
            else:
                a[:, 1] = f["rule_ids"][a[:, 1]]
                a[:, 2:] = new[a[:, 2:] + eo[b]]
            parts.append(a)
        w = {"L": 3, "U": 3, "B": 4}[k]
        return np.concatenate(parts) if parts else np.zeros((0, w), dtype=np.int64)

    x = {"n_edges": len(level), "level_sizes": np.bincount(level).tolist()}
    if vectors:
        x["vectors"] = torch.from_numpy(np.concatenate([f["vectors"] for f in forests])).to(device).float()
    else:
        x["words"] = [f["words"] for f in forests]
    x["span"] = torch.from_numpy(span).long().to(device)
    x["cats"] = torch.from_numpy(cats).to(device)
    for k in KINDS:
        a = links(k)
        g = np.concatenate([f["gold"][k] for f in forests]) if all(f["gold"] for f in forests) else None
        x[k] = torch.from_numpy(a).to(device)
        x[k + "_gold"] = torch.from_numpy(g).to(device) if g is not None else None
        # positions sorted by mother, and the start of each level in them
        perm = np.argsort(a[:, 0], kind="stable") if len(a) else np.zeros(0, dtype=np.int64)
        bounds = np.searchsorted(a[perm, 0], np.cumsum([0] + x["level_sizes"]))
        x[k + "_perm"] = torch.from_numpy(perm).to(device)
        x[k + "_bounds"] = bounds.tolist()
    roots = [new[f["roots"] + eo[b]] for b, f in enumerate(forests)]
    x["roots"] = torch.from_numpy(np.concatenate(roots)).long().to(device)
    x["root_sentence"] = torch.from_numpy(
        np.concatenate([np.full(len(r), b) for b, r in enumerate(roots)])).long().to(device)
    x["n_sentences"] = len(forests)
    return x


# ---------------------------------------------------------------------------
# Model


class ForestModel(nn.Module):
    """With `tagger`, the supertagger (encoder and classifier) is part of the
    model and trained; otherwise only its classifier `head` is used, frozen."""

    def __init__(self, dim, head: nn.Linear, vocab: Vocab, hidden=ForestModelConfig.hidden,
                 dropout=ForestModelConfig.dropout, tagger: Supertagger | None = None, autocast_bf16=False,
                 lex_mlp=False, unknown_template_score=ForestModelConfig.unknown_template_score):
        super().__init__()
        self.vocab = vocab
        self.hidden = hidden
        self.dropout_p = dropout
        self.lex_mlp = lex_mlp
        self.tagger = tagger
        # of the labels of the supertagger it was trained with (see save)
        self.labels_digest = labels_digest(tagger.labels) if tagger is not None else None
        self.autocast_bf16 = autocast_bf16
        self.head = head
        if tagger is None:
            for p in self.head.parameters():
                p.requires_grad = False
        self.dropout = nn.Dropout(dropout)
        self.start = nn.Linear(dim, hidden)
        self.end = nn.Linear(dim, hidden)
        n_cat = len(vocab.cat_values) + 1
        self.cat = nn.EmbeddingBag(n_cat, hidden, mode="sum")
        self.rule = nn.Embedding(max(vocab.rules.values(), default=0) + 1, hidden)
        # an unknown rule or value (id 0, in no training forest) adds nothing
        with torch.no_grad():
            self.cat.weight[0].zero_()
            if 0 not in vocab.rules.values():  # (a vocabulary may number the rules from 0)
                self.rule.weight[0].zero_()
        self.unary = nn.Sequential(nn.Linear(4 * hidden, hidden), nn.ReLU(), nn.Dropout(dropout),
                                   nn.Linear(hidden, 1))
        self.binary = nn.Sequential(nn.Linear(7 * hidden, hidden), nn.ReLU(), nn.Dropout(dropout),
                                    nn.Linear(hidden, 1))
        if lex_mlp:
            # a correction of the supertagger's score of a lexical entry, from
            # the word's vector and the template (the last id: unknown templates)
            self.word = nn.Linear(dim, hidden)
            self.template = nn.Embedding(head.out_features + 1, hidden)
            self.lexical = nn.Sequential(nn.Linear(2 * hidden, hidden), nn.ReLU(), nn.Dropout(dropout),
                                         nn.Linear(hidden, 1))
        self.lex_scale = nn.Parameter(torch.tensor(1.0))
        self.lex_bias = nn.Parameter(torch.tensor(0.0))
        self.unknown_template = nn.Parameter(torch.tensor(float(unknown_template_score)))

    def word_vectors(self, words):
        """Word vectors by the (trained) encoder, of all sentences concatenated."""
        device = self.start.weight.device
        with torch.autocast(device.type, dtype=torch.bfloat16, enabled=self.autocast_bf16):
            h = self.tagger.vectors(words, device)
        return torch.cat([h[b, :len(ws)] for b, ws in enumerate(words)])

    def scores(self, x):
        """Scores of the lexical, unary and binary links (in their order), and
        the supertagger's logits."""
        h = x["vectors"] if "vectors" in x else self.word_vectors(x["words"])
        logits = self.head(h)
        logp = torch.log_softmax(logits, -1)
        h = self.dropout(h)
        start, end = self.start(h), self.end(h)
        span = lambda e: start[x["span"][e, 0]] + end[x["span"][e, 1] - 1]
        cat = self.cat(x["cats"])
        lex, un, bi = x["L"], x["U"], x["B"]
        known = lex[:, 2] >= 0
        lp = torch.where(known, logp[lex[:, 1], lex[:, 2].clamp(min=0)], self.unknown_template)
        ls = self.lex_scale * lp + self.lex_bias
        if self.lex_mlp:
            t = torch.where(known, lex[:, 2], self.template.num_embeddings - 1)
            ls = ls + self.lexical(torch.cat([self.word(h)[lex[:, 1]], self.template(t)], -1)).squeeze(-1)
        us = chunked(lambda l: self.unary(torch.cat([span(l[:, 0]), cat[l[:, 0]], cat[l[:, 2]],
                                                      self.rule(l[:, 1])], -1)), un)
        bs = chunked(lambda l: self.binary(torch.cat([span(l[:, 0]), span(l[:, 2]), span(l[:, 3]),
                                                       cat[l[:, 0]], cat[l[:, 2]], cat[l[:, 3]],
                                                       self.rule(l[:, 1])], -1)), bi)
        return {"L": ls, "U": us, "B": bs, "logits": logits}

    def log_z(self, x, s):
        """log Z of each sentence by the inside algorithm."""
        dev = s["L"].device
        parts, a = [], 0
        for lv, size in enumerate(x["level_sizes"]):
            done = torch.cat(parts) if parts else torch.zeros(0, device=dev)
            ms, vs = [], []
            for k in KINDS:
                lo, hi = x[k + "_bounds"][lv], x[k + "_bounds"][lv + 1]
                if lo == hi:
                    continue
                p = x[k + "_perm"][lo:hi]
                l, v = x[k][p], s[k][p]
                if k == "U":
                    v = v + done[l[:, 2]]
                elif k == "B":
                    v = v + done[l[:, 2]] + done[l[:, 3]]
                ms.append(l[:, 0] - a)
                vs.append(v)
            m, v = torch.cat(ms), torch.cat(vs)
            parts.append(scatter_logsumexp(v, m, size))
            a += size
        ins = torch.cat(parts)
        return scatter_logsumexp(ins[x["roots"]], x["root_sentence"], x["n_sentences"])

    def loss(self, x, tag_weight=0.0):
        """Negative log-likelihood of the gold derivations (summed), and the
        supertagger's loss on the gold lexical entries (summed)."""
        s = self.scores(x)
        gold = sum(s[k][x[k + "_gold"]].sum() for k in KINDS)
        nll = self.log_z(x, s).sum() - gold
        if not tag_weight:
            return nll, torch.zeros((), device=nll.device)
        lex = x["L"][x["L_gold"]]
        lex = lex[lex[:, 2] >= 0]
        tag = nn.functional.cross_entropy(s["logits"][lex[:, 1]], lex[:, 2], reduction="sum")
        return nll, tag

    def save(self, dir: Path, tagger: str):
        """A trained supertagger is saved in `dir/tagger`; otherwise `tagger`
        names the one used (its labels are those of the classifier `head`:
        the config has their number and digest, to check the supertagger
        given at parse time)."""
        dir.mkdir(parents=True, exist_ok=True)
        if self.tagger is not None:
            self.tagger.save(dir / "tagger")
            tagger, labels = "tagger", self.tagger.labels  # in the model's directory
        else:
            tagger = str(Path(tagger).resolve())
            labels = json.loads((Path(tagger) / "labels.json").read_text())
        state = {k: v for k, v in self.state_dict().items() if not k.startswith("tagger.")}
        torch.save(saved_state(state), dir / "forest_model.pt")
        (dir / "config.json").write_text(json.dumps({
            "tagger": tagger, "finetuned": self.tagger is not None,
            "labels": len(labels), "labels_digest": labels_digest(labels),
            "hidden": self.hidden, "dropout": self.dropout_p, "lex_mlp": self.lex_mlp,
            "vocab": self.vocab.to_json(), "dim": self.start.in_features}))

    @classmethod
    def load(cls, dir: Path) -> "ForestModel":
        dir = Path(dir)
        if not (dir / "forest_model.pt").is_file() or not (dir / "config.json").is_file():
            what = ("no such directory" if not dir.exists() else "not a directory" if not dir.is_dir()
                    else "a supertagger, not a disambiguation model" if (dir / "labels.json").exists()
                    else "not a disambiguation model (no forest_model.pt and config.json)")
            raise ValueError(f"{dir}: {what}")
        c = json.loads((dir / "config.json").read_text())
        vocab = Vocab(c["vocab"]["rules"], c["vocab"]["cat_values"])
        opts = {"hidden": c.get("hidden", ForestModelConfig.hidden), "lex_mlp": c.get("lex_mlp", False),
                "dropout": c.get("dropout", ForestModelConfig.dropout)}
        if c.get("finetuned"):  # its own supertagger, in the model's directory
            tagger = Supertagger.load(dir / "tagger")
            model = cls(c["dim"], tagger.head, vocab, tagger=tagger, **opts)
        else:
            # (a config without the number of labels: that of the
            # supertagger's labels)
            n = c.get("labels") or len(json.loads((Path(c["tagger"]) / "labels.json").read_text()))
            model = cls(c["dim"], nn.Linear(c["dim"], n), vocab, **opts)
        model.labels_digest = c.get("labels_digest")
        # the supertagger's parameters are not in the file (it has its own)
        missing, unexpected = model.load_state_dict(
            torch.load(dir / "forest_model.pt", map_location="cpu"), strict=False)
        missing = [k for k in missing if not k.startswith("tagger.")]
        if missing or unexpected:
            raise ValueError(f"{dir / 'forest_model.pt'}: parameters missing {missing}, unexpected {unexpected}")
        return model


def chunked(score, links, size=1 << 17):
    """Scores of links (an MLP of their inputs), `size` links at a time: the
    inputs of all the links of huge forests do not fit in memory (and MPS
    cannot multiply a matrix with more than 2^32 elements)."""
    if len(links) <= size:
        return score(links).squeeze(-1)
    return torch.cat([score(links[k:k + size]) for k in range(0, len(links), size)]).squeeze(-1)


def scatter_logsumexp(v, index, size):
    top = torch.full((size,), -1e9, device=v.device).scatter_reduce(
        0, index, v.detach(), "amax", include_self=True)
    z = torch.zeros(size, device=v.device).scatter_add(0, index, torch.exp(v - top[index]))
    return top + torch.log(z.clamp(min=1e-30))


# ---------------------------------------------------------------------------
# Training and decoding


def batches(forests, size, shuffle):
    idx = list(range(len(forests)))
    if shuffle:
        random.shuffle(idx)
    for k in range(0, len(idx), size):
        yield [forests[i] for i in idx[k:k + size]]


def streamed_batches(paths, n_files, size, read):
    """Shuffled batches of the forests of the files `paths` (read by `read`),
    with `n_files` files in memory at a time: the files in a random order,
    the forests of the files in memory shuffled together (those left over
    from a full batch go with the next files)."""
    paths = random.sample(paths, len(paths))
    rest = []
    for k in range(0, len(paths), n_files):
        forests = rest + read(paths[k:k + n_files])
        random.shuffle(forests)
        full = len(forests) - len(forests) % size if k + n_files < len(paths) else len(forests)
        yield from batches(forests[:full], size, False)
        rest = forests[full:]


def nll(model, forests, device, batch_size: int):
    model.eval()
    total = 0.0
    with torch.no_grad():
        for b in batches(forests, batch_size, False):
            total += model.loss(collate(b, device, model.tagger is None))[0].item()
    return total / max(1, len(forests))


def train(train: list[Path], dev: list[Path], out: Path, config: ForestModelConfig, grammar: Path | None = None,
          device=None) -> "ForestModel":
    """Trains the disambiguation model on the prepared forests of the files
    `train` (see `save_prepared`; the forests without gold are left out),
    with the negative log-likelihood of `dev` reported after each epoch; the
    model of each epoch N is saved in `out/epoch-N`, that of the last epoch
    in `out` (returned), with the settings (`out/train_config.json`).
    `grammar`: the grammar.toml the forests were made with, copied into
    `out/grammar` (the model's grammar; it needs `[semantics]`).  The files
    of forests are of one supertagger (see `save_prepared`).
    `device`: default `default_device()`."""
    c = config
    device = torch.device(device) if device is not None else default_device()
    if not train or not dev:
        raise ValueError(f"no {'training' if not train else 'development'} data")
    tagger = str(Path(read_prepared(train[0])["tagger"]).resolve())
    if grammar is not None:
        check_grammar(grammar)
    out = check_output_dir(out, "disambiguation model")
    if c.finetune and (out / "tagger").exists() and (out / "tagger").resolve() == Path(tagger):
        raise ValueError(f"{out / 'tagger'}: the supertagger of the forests, not to be overwritten by the model's "
                         "own (--out another directory)")
    random.seed(c.seed)
    torch.manual_seed(c.seed)
    t0 = time.time()
    try:
        t = Supertagger.load(Path(tagger))
    except ValueError as e:
        raise ValueError(f"{train[0]}: the supertagger of the forests: {e}") from None
    digest = labels_digest(t.labels)  # of every file of forests
    vocab, dim = Vocab(), None

    def read(paths, build=False):
        """The forests with gold of `paths`, with the vocabulary ids (and
        without the stored word vectors when the encoder computes them)."""
        nonlocal dim
        out = [f for f in load(paths, digest, "its supertagger now (changed since they were made)")
               if f.get("gold") is not None]
        if build:
            vocab.build(out)
        for f in out:
            dim = dim or f["vectors"].shape[1]
            vocab.index(f)
            if c.finetune:
                del f["vectors"]
        return out

    if c.buffer_files:  # the vocabulary and the number of forests by one pass over the files
        data, n_data = None, sum(len(read([p], build=True)) for p in train)
    else:
        data = read(train, build=True)
        n_data = len(data)
    dev_data = read(dev)
    if not n_data or not dev_data:
        raise ValueError(f"no forests with the gold derivation in the {'training' if not n_data else 'development'} "
                         "data")
    model = ForestModel(dim, t.head, vocab, c.hidden, c.dropout,
                        tagger=t if c.finetune else None, autocast_bf16=c.autocast_bf16,
                        lex_mlp=c.lex_mlp, unknown_template_score=c.unknown_template_score).to(device)
    print(f"train: {n_data} forests with gold, dev: {len(dev_data)}; {len(vocab.rules)} rules, "
          f"{len(vocab.cat_values)} category values; loaded in {time.time() - t0:.0f}s; {device}"
          f"{'; encoder trained' if c.finetune else ''}", flush=True)
    encoder = [p for n, p in model.named_parameters() if n.startswith("tagger.encoder.")]
    rest = [p for n, p in model.named_parameters()
            if p.requires_grad and not n.startswith("tagger.encoder.")]
    groups = [{"params": rest, "lr": c.lr}]
    if encoder:
        groups.append({"params": encoder, "lr": c.encoder_lr})
    opt = torch.optim.AdamW(groups, weight_decay=c.weight_decay)
    steps = c.epochs * math.ceil(n_data / c.batch_size)
    warmup = int(c.warmup * steps) if c.finetune else 0
    sched = torch.optim.lr_scheduler.LambdaLR(
        opt, lambda i: min(1.0, (i + 1) / warmup) if i < warmup else
        (max(0.0, (steps - i) / max(1, steps - warmup)) if c.finetune else 1.0))
    tag_weight = c.tag_weight if c.finetune else 0.0
    for epoch in range(1, c.epochs + 1):
        model.train()
        start, total, n = time.time(), 0.0, 0
        for b in (batches(data, c.batch_size, True) if data is not None else
                  streamed_batches(train, c.buffer_files, c.batch_size, read)):
            nll_sum, tag_sum = model.loss(collate(b, device, not c.finetune), tag_weight)
            opt.zero_grad()
            ((nll_sum + tag_weight * tag_sum) / len(b)).backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), c.clip)
            opt.step()
            sched.step()
            if device.type == "mps":
                # MPS keeps the memory of every batch shape cached: 25 GB after a few
                # thousand forests of the GENIA with the encoder trained (2 GB in use)
                torch.mps.empty_cache()
            total += nll_sum.item()
            n += len(b)
        dev_nll = nll(model, dev_data, device, c.eval_batch_size)
        print(f"epoch {epoch}: train nll {total / n:.4f}, dev nll {dev_nll:.4f}, "
              f"{time.time() - start:.0f}s", flush=True)
        if epoch == 1:
            remove_epochs(out, "disambiguation model")
            if grammar is not None:  # the model's grammar (MODEL/grammar), with its templates
                import enju_parser
                enju_parser.save_grammar(grammar, out / "grammar")
        # the last epoch's model, not the one of the lowest dev nll (the dev nll does not follow
        # the accuracy of the dependencies)
        d = out / f"epoch-{epoch}"
        model.save(d, tagger)
        if grammar is not None and not (d / "grammar").exists():
            (d / "grammar").symlink_to("../grammar")
        model.save(out, tagger)
        save_config(out / "train_config.json", c)
    return model


def check_grammar(grammar: Path):
    """An error unless `grammar` (a grammar.toml) can be loaded and has the
    `[semantics]` of the analysis."""
    import enju_parser
    try:
        with open(grammar, "rb") as f:
            semantics = "semantics" in tomllib.load(f)
        enju_parser.Grammar(str(grammar))
    except OSError as e:
        raise ValueError(f"{grammar}: {e.strerror}") from None
    except (tomllib.TOMLDecodeError, UnicodeDecodeError, ValueError) as e:
        raise ValueError(f"{grammar}: {e}") from None
    if not semantics:
        raise ValueError(f"{grammar}: no [semantics] (of the analysis of the model's parses)")


def forest_scores(model: "ForestModel", forests: list[dict], device, vectors: bool = True) -> list[dict]:
    """The scores of the links of each forest (scored together), by kind,
    in float32 on the CPU."""
    s = model.scores(collate(forests, device, vectors))
    counts = {k: [len(f[LINK_ARRAYS[k]]) for f in forests] for k in KINDS}
    split = {k: torch.split(s[k].float().cpu(), counts[k]) for k in KINDS}
    return [{k: split[k][j] for k in KINDS} for j in range(len(forests))]


def viterbi(f, s) -> str | None:
    """The best derivation of a forest as a tree string."""
    n = len(f["level"])
    best = np.full(n, -np.inf)
    back = [None] * n
    arrays = {k: f[LINK_ARRAYS[k]] for k in KINDS}
    for kind, i in zip(f["kind"], f["index"]):  # mothers in topological order
        k = KINDS[kind]
        link = arrays[k][i]
        dtrs = () if k == "L" else tuple(link[2:])
        v = s[k][i] + sum(best[d] for d in dtrs)
        if v > best[link[0]]:
            best[link[0]], back[link[0]] = v, (k, i, dtrs)
    root = max(f["roots"], key=lambda r: best[r])

    def tree(e):
        k, i, dtrs = back[e]
        if k == "L":
            return quoted(f["templates"][i])
        rule = f["rules"][arrays[k][i][1]]
        return f"({rule} {' '.join(tree(d) for d in dtrs)})"

    return tree(root)


def decode(model_dir: Path, data_path: Path, out_path: Path, device, batch_size: int):
    """Writes the best derivation of each prepared forest of `data_path`
    (`-` for a sentence without one) by the model of `model_dir`."""
    model = ForestModel.load(Path(model_dir)).to(device).eval()
    data = read_prepared(data_path, model.labels_digest)["forests"]
    with open(out_path, "w") as out, torch.no_grad():
        for b in batches(data, batch_size, False):
            parsed = [f for f in b if "level" in f]
            for f in parsed:
                model.vocab.index(f)
            scores = []
            if parsed:
                scores = [{k: v.numpy() for k, v in s.items()}
                          for s in forest_scores(model, parsed, device, model.tagger is None)]
            it = iter(scores)
            for f in b:
                out.write((viterbi(f, next(it)) if "level" in f else "-") + "\n")
