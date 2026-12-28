"""The POS classifier of the Enju pipeline: a linear classifier of the Penn
Treebank POS tags of words on the vectors of the supertagger's encoder
(frozen), for the base forms of the words (enju_parser.enju.enju_base_form)
that the Enju grammar's output has.

It is saved in the supertagger's directory (pos_head.pt, pos_labels.json;
the settings of training in pos_config.json) and trained by `enju
train-pos` (`train_enju_pos`), after the supertagger (with `train-forest
--finetune`, on the model's own supertagger).
"""

import json
import time
from dataclasses import dataclass
from pathlib import Path

import torch
from torch import nn
from torch.nn import functional as F

from .config import OVER_0, POSITIVE, check, save_config
from .data import length_batches
from .model import Supertagger, default_device, saved_state
from .tagger_train import IGNORE, fitting


@dataclass
class EnjuPosConfig:
    """Training the POS classifier (`enju train-pos`; the table [pos] of the
    configuration file)."""
    epochs: int = 5
    lr: float = 1e-3
    batch_size: int = 1024  # words
    vector_batch_size: int = 64  # sentences, computing the words' vectors
    seed: int = 1

    def __post_init__(self):
        check(self, epochs=POSITIVE, lr=OVER_0, batch_size=POSITIVE, vector_batch_size=POSITIVE)


class EnjuPosClassifier(nn.Module):
    """POS tags (`labels`) of the vectors of words (of the supertagger's
    encoder, `hidden` wide)."""

    def __init__(self, hidden: int, labels: list[str]):
        super().__init__()
        self.labels = labels
        self.head = nn.Linear(hidden, len(labels))

    def forward(self, h: torch.Tensor) -> torch.Tensor:
        return self.head(h)

    def predict(self, h: torch.Tensor) -> torch.Tensor:
        """The ids of the best tags of the vectors (..., hidden): an `extra`
        of Supertagger.tag."""
        return self.head(h).argmax(-1)

    def tags(self, ids: torch.Tensor) -> list[str]:
        """The tags of the ids of a sentence's words (of `predict`)."""
        return [self.labels[i] for i in ids.tolist()]

    def save(self, tagger: Path):
        """Into the directory of its supertagger."""
        torch.save(saved_state(self.head.state_dict()), tagger / "pos_head.pt")
        (tagger / "pos_labels.json").write_text(json.dumps(self.labels, indent=0))

    @classmethod
    def load(cls, tagger: Path) -> "EnjuPosClassifier":
        """The POS classifier of the supertagger saved in `tagger`."""
        if not (tagger / "pos_head.pt").exists():
            raise ValueError(f"{tagger}: the supertagger has no POS classifier (see train-pos)")
        state = torch.load(tagger / "pos_head.pt", map_location="cpu")  # cast to float32
        model = cls(state["weight"].shape[1], json.loads((tagger / "pos_labels.json").read_text()))
        model.head.load_state_dict(state)
        return model


def train_enju_pos(tagger: Path, train: list[tuple[list[str], list[str]]], dev: list[tuple[list[str], list[str]]],
                   config: EnjuPosConfig, device=None) -> EnjuPosClassifier:
    """Trains a POS classifier on the frozen encoder of the supertagger saved
    in `tagger` and saves it there: `train` and `dev` are sentences as
    (words, POS tags; those longer than the encoder's input are left
    out)."""
    c = config
    tagger = Path(tagger)
    torch.manual_seed(c.seed)
    device = torch.device(device) if device is not None else default_device()
    model = Supertagger.load(tagger).to(device).eval()
    train = fitting(model, train, lambda s: s[0], "train")
    dev = fitting(model, dev, lambda s: s[0], "dev")
    if not any(s[0] for s in train) or not any(s[0] for s in dev):
        raise ValueError(f"no words in the {'training' if not any(s[0] for s in train) else 'development'} data")
    tags = sorted({p for _, ps in train for p in ps})
    index = {t: i for i, t in enumerate(tags)}
    unseen = sorted({p for _, ps in dev for p in ps} - set(tags))
    if unseen:
        n = sum(p not in index for _, ps in dev for p in ps)
        print(f"dev: {n} words with tags not in the training data, counted as wrong ({', '.join(unseen[:10])}"
              f"{', ...' if len(unseen) > 10 else ''})", flush=True)

    def vectors(sents):
        xs, ys = [], []
        for idx in length_batches(range(len(sents)), lambda i: len(sents[i][0]), c.vector_batch_size):
            for i, h in zip(idx, model.word_vectors([sents[i][0] for i in idx], device)):
                xs.append(h.half())
                ys.extend(index.get(p, IGNORE) for p in sents[i][1])
        return torch.cat(xs), torch.tensor(ys, device=device)

    start = time.time()
    x, y = vectors(train)
    dx, dy = vectors(dev)
    print(f"vectors of {len(y)} + {len(dy)} words in {time.time() - start:.0f}s; {len(tags)} tags",
          flush=True)
    pos = EnjuPosClassifier(model.encoder.config.hidden_size, tags).to(device)
    opt = torch.optim.AdamW(pos.parameters(), lr=c.lr)
    for epoch in range(1, c.epochs + 1):
        pos.train()
        perm = torch.randperm(len(y), device=device)
        for k in range(0, len(y), c.batch_size):
            i = perm[k:k + c.batch_size]
            loss = F.cross_entropy(pos(x[i].float()), y[i], ignore_index=IGNORE)
            opt.zero_grad()
            loss.backward()
            opt.step()
        pos.eval()
        with torch.no_grad():
            pred = torch.cat([pos(dx[k:k + c.batch_size].float()).argmax(-1)
                              for k in range(0, len(dy), c.batch_size)])
        print(f"epoch {epoch}: dev POS accuracy {(pred == dy).float().mean().item():.4f}", flush=True)
    pos.cpu().save(tagger)
    save_config(tagger / "pos_config.json", c)
    print(f"saved to {tagger}")
    return pos
