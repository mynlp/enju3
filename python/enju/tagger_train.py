"""Training and evaluating the supertagger (for any grammar; the settings
are config.SupertaggerConfig)."""

import dataclasses
import math
import random
import time
from collections import Counter
from pathlib import Path

import torch
from torch.nn import functional as F
from transformers import get_linear_schedule_with_warmup

from .config import SupertaggerConfig, save_config
from .data import TaggedSentence, length_batches
from .model import (
    Supertagger,
    check_output_dir,
    default_device,
    remove_epochs,
    within_beam,
)

IGNORE = -100
UNKNOWN = "UNK"


def sentence_batches(sents: list, size: int, shuffle: bool) -> list[list]:
    """Batches of sentences (with `words`) of similar lengths (less padding);
    batch order shuffled when training."""
    out = [[sents[i] for i in b] for b in length_batches(range(len(sents)), lambda i: len(sents[i].words), size)]
    if shuffle:
        random.shuffle(out)
    return out


def fitting(model: Supertagger, items: list, words=lambda s: s.words, name: str = "") -> list:
    """The items (sentences, with their words by `words`) that fit in the
    encoder's input; the number of the others is printed."""
    fits = model.fits([words(x) for x in items])
    if not all(fits):
        print(f"{name}{': ' if name else ''}{fits.count(False)} sentences left out, too long for the encoder "
              f"({model.max_subwords} subwords)", flush=True)
        return [x for x, fit in zip(items, fits) if fit]
    return items


def predict(model: Supertagger, sents: list[list[str]], dev, batch_size: int):
    """Log-probabilities over all labels, one (words, labels) tensor per sentence."""
    model.eval()
    out = [None] * len(sents)
    with torch.no_grad():
        for idx in length_batches(range(len(sents)), lambda i: len(sents[i]), batch_size):
            logits = model(**model.encode([sents[i] for i in idx], dev))
            logp = F.log_softmax(logits.float(), -1).cpu()
            for b, i in enumerate(idx):
                out[i] = logp[b, :len(sents[i])]
    return out


def evaluate(model, sents: list[TaggedSentence], dev, betas: tuple[float, ...] = SupertaggerConfig.eval_betas,
             batch_size: int = SupertaggerConfig.eval_batch_size) -> dict:
    """Accuracy of the best label, and for each beam width beta how often the gold
    entry is kept when keeping labels with p >= beta * p_best (and how many are kept);
    the negative log-likelihood of the gold labels (of the words whose gold label is
    one of the model's, as the training loss).  The sentences fit in the
    encoder's input (see `fitting`)."""
    logps = predict(model, [s.words for s in sents], dev, batch_size)
    index = {label: i for i, label in enumerate(model.labels)}
    n, ok, size = 0, Counter(), Counter()  # keys: beta, or None for the best label
    nll, n_known = 0.0, 0
    for s, logp in zip(sents, logps):
        for i, gold in enumerate(s.templates):
            n += 1
            scores, g = logp[i], index.get(gold, -1)
            if g >= 0:
                nll, n_known = nll - float(scores[g]), n_known + 1
            ok[None] += int(scores.argmax()) == g
            for beta in betas:
                keep = within_beam(scores, beta)
                ok[beta] += g >= 0 and bool(keep[g])
                size[beta] += int(keep.sum())
    r = {"words": n, "acc": ok[None] / max(n, 1)}
    for beta in betas:
        r[f"beam{beta}_recall"] = ok[beta] / max(n, 1)
        r[f"beam{beta}_avg"] = size[beta] / max(n, 1)
    r["nll"] = nll / max(n_known, 1)
    return r


def show(r: dict) -> str:
    return " ".join(f"{k}={v:.4f}" if isinstance(v, float) else f"{k}={v}" for k, v in r.items())


def train_supertagger(train_sents: list[TaggedSentence], dev_sents: list[TaggedSentence], out: Path,
                      config: SupertaggerConfig, device=None) -> Supertagger:
    """Trains a supertagger on sentences with `words` and gold `templates`
    (the names of their lexical entries; "UNK" for none of the grammar's,
    not learned): the encoder `config.encoder` and a classifier over the
    templates of the training data.  The model of each epoch is saved in
    `out/epoch-N`, that of the best accuracy on `dev_sents` in `out`
    (returned), with the settings (`out/train_config.json`).  The sentences
    longer than the encoder's input are left out.  `device`: default
    `default_device()`."""
    c = config
    out = check_output_dir(out, "supertagger")
    random.seed(c.seed)
    torch.manual_seed(c.seed)
    dev = torch.device(device) if device is not None else default_device()
    counts = Counter(t for s in train_sents for t in s.templates)
    # "UNK": a lexical entry not in the grammar's templates (see data.py); not learned.
    labels = sorted(t for t in counts if t != UNKNOWN)
    index = {l: i for i, l in enumerate(labels)}
    print(f"train: {len(train_sents)} sentences, {sum(counts.values())} words, "
          f"{len(labels)} labels; dev: {len(dev_sents)} sentences; device: {dev}", flush=True)

    model = Supertagger(c.encoder, labels, dropout=c.dropout, max_subwords=c.max_subwords).to(dev)
    if model.max_subwords < c.max_subwords:
        print(f"max_subwords: {model.max_subwords}, the encoder's input", flush=True)
        c = dataclasses.replace(c, max_subwords=model.max_subwords)
    train_sents = fitting(model, train_sents, name="train")
    dev_sents = fitting(model, dev_sents, name="dev")
    if not any(t in index for s in train_sents for t in s.templates):
        raise ValueError("no labelled words in the training data (templates other than UNK, in sentences that "
                         "fit in the encoder's input)")
    if not any(s.words for s in dev_sents):
        raise ValueError("no words in the development data (in sentences that fit in the encoder's input)")
    head = list(model.head.parameters())
    optimizer = torch.optim.AdamW([
        {"params": model.encoder.parameters(), "lr": c.lr},
        {"params": head, "lr": c.head_lr},
    ], weight_decay=c.weight_decay)
    steps = c.epochs * math.ceil(len(train_sents) / c.batch_size)
    scheduler = get_linear_schedule_with_warmup(optimizer, int(c.warmup * steps), steps)

    best = -1.0
    for epoch in range(1, c.epochs + 1):
        model.train()
        start, total, nw = time.time(), 0.0, 0
        for k, batch in enumerate(sentence_batches(train_sents, c.batch_size, shuffle=True), 1):
            gold = torch.full((len(batch), max(len(s.words) for s in batch)), IGNORE)
            for b, s in enumerate(batch):
                gold[b, :len(s.words)] = torch.tensor([index.get(t, IGNORE) for t in s.templates])
            logits = model(**model.encode([s.words for s in batch], dev))
            loss = F.cross_entropy(logits.flatten(0, 1), gold.to(dev).flatten(),
                                   ignore_index=IGNORE)
            optimizer.zero_grad()
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), c.clip)
            optimizer.step()
            scheduler.step()
            w = int((gold != IGNORE).sum())
            if w:  # (the loss of a batch without labelled words is NaN)
                total, nw = total + loss.item() * w, nw + w
            if k % c.log_every == 0:
                print(f"epoch {epoch} batch {k} loss {total / max(nw, 1):.4f} "
                      f"({nw / (time.time() - start):.0f} words/s)", flush=True)
        r = evaluate(model, dev_sents, dev, c.eval_betas, c.eval_batch_size)
        print(f"epoch {epoch}: train loss {total / max(nw, 1):.4f}, dev {show(r)}, "
              f"{time.time() - start:.0f}s", flush=True)
        if epoch == 1:
            remove_epochs(out, "supertagger")
        model.save(out / f"epoch-{epoch}")
        if r["acc"] > best:
            best = r["acc"]
            model.save(out)
            save_config(out / "train_config.json", c)
            print(f"saved to {out}", flush=True)
    return Supertagger.load(out)

