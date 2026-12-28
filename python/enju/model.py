"""Supertagger: a pretrained encoder and a linear classifier over lexical entries.

Each word is represented by the encoder state of its first subword.

Models are saved in bfloat16 (half the size, the same accuracy) and loaded
in float32.
"""

import hashlib
import json
import math
import os
import re
import shutil
import sys
from collections.abc import Callable
from pathlib import Path

import torch
from torch import nn
from transformers import AutoModel, AutoTokenizer

from .config import SupertaggerConfig


def default_device() -> torch.device:
    """A GPU (CUDA or MPS) if PyTorch can use one, else the CPU (with a
    warning if there is an NVIDIA GPU that PyTorch cannot use)."""
    if torch.cuda.is_available():
        return torch.device("cuda")
    if torch.backends.mps.is_available():
        return torch.device("mps")
    if os.path.exists("/proc/driver/nvidia/version") or shutil.which("nvidia-smi"):
        # e.g. a PyTorch built for a newer CUDA than the driver supports
        built = f"built for CUDA {torch.version.cuda}" if torch.version.cuda else "built without CUDA"
        print(f"warning: there is an NVIDIA GPU, but PyTorch {torch.__version__} ({built}) cannot use it: "
              "running on the CPU, much slower.  Install a PyTorch build for a CUDA version that the "
              "GPU's driver supports (e.g. uv sync --extra cu126 for a driver for CUDA 12; see the README).",
              file=sys.stderr)
    return torch.device("cpu")


def within_beam(logp: torch.Tensor, beta: float) -> torch.Tensor:
    """Which lexical entries are kept by the beam of width `beta`: those with
    p >= beta * p(best) of the word, from the log probabilities (..., labels)."""
    return logp >= logp.max(-1, keepdim=True).values + math.log(beta)


def labels_digest(labels: list[str]) -> str:
    """A digest of a list of labels, to check that a model and a supertagger
    have the same ones."""
    return hashlib.sha1("\n".join(labels).encode()).hexdigest()


# The kinds of models, by the file of their parameters.
MODEL_FILES = {"supertagger": "head.pt", "disambiguation model": "forest_model.pt"}


def model_kind(dir: Path) -> str | None:
    """The kind of the model saved in a directory (a key of MODEL_FILES), or
    None."""
    dir = Path(dir)
    if (dir / "forest_model.pt").exists():
        return "disambiguation model"
    if (dir / "labels.json").exists() or (dir / "head.pt").exists():
        return "supertagger"
    return None


def check_output_dir(out: Path, kind: str) -> Path:
    """An error unless `out` can be the directory of a model of `kind` being
    trained (a key of MODEL_FILES): not a file, nor a model of the other
    kind."""
    out = Path(out)
    if out.exists() and not out.is_dir():
        raise ValueError(f"{out}: not a directory")
    other = model_kind(out)
    if other not in (None, kind):
        raise ValueError(f"{out}: a {other}, not a {kind}")
    return out


def remove_epochs(out: Path, kind: str):
    """Removes the models of the epochs of an earlier training of a model of
    `kind` in `out` (`epoch-N` with the file of the kind's parameters)."""
    for d in Path(out).glob("epoch-*"):
        if re.fullmatch(r"epoch-[0-9]+", d.name) and (d / MODEL_FILES[kind]).is_file():
            shutil.rmtree(d)


def saved_state(state: dict) -> dict:
    """A state dict with its floating-point tensors in bfloat16, for saving."""
    return {k: v.detach().to(torch.bfloat16) if v.is_floating_point() else v
            for k, v in state.items()}


def input_limit(tokenizer, config) -> int | None:
    """The subwords of the encoder's input at most (with its special tokens),
    as far as its tokenizer and configuration tell (None: unknown)."""
    limits = []
    if tokenizer.model_max_length < 1e9:  # (a huge number when it is not set)
        limits.append(tokenizer.model_max_length)
    positions = getattr(config, "max_position_embeddings", None)
    if positions:
        if "roberta" in getattr(config, "model_type", ""):  # positions counted from padding_idx + 1
            positions -= (config.pad_token_id or 0) + 1
        limits.append(positions)
    return min(limits) if limits else None


class Supertagger(nn.Module):
    """`max_subwords`: the encoder's input at most (with its special tokens,
    such as <s> and </s>); at most what the encoder takes (`input_limit`)."""

    def __init__(self, encoder: str, labels: list[str], dropout: float = SupertaggerConfig.dropout,
                 max_subwords: int = SupertaggerConfig.max_subwords):
        super().__init__()
        self.labels = labels
        self.tokenizer = AutoTokenizer.from_pretrained(encoder, add_prefix_space=True)
        # in float32 whatever the saved precision (a model may be saved in bfloat16)
        self.encoder = AutoModel.from_pretrained(encoder, dtype=torch.float32)
        limit = input_limit(self.tokenizer, self.encoder.config)
        self.max_subwords = min(max_subwords, limit) if limit is not None else max_subwords
        self.dropout = nn.Dropout(dropout)
        self.head = nn.Linear(self.encoder.config.hidden_size, len(labels))

    @torch.no_grad()
    def word_vectors(self, sents: list[list[str]], device) -> list[torch.Tensor]:
        """The vector of each word of each sentence (eval mode)."""
        h = self.vectors(sents, device)
        return [h[b, :len(s)] for b, s in enumerate(sents)]

    @torch.no_grad()
    def tag(self, sents: list[list[str]], device, extra: Callable[[torch.Tensor], torch.Tensor] | None = None
            ) -> list[tuple[torch.Tensor, torch.Tensor, torch.Tensor | None] | None]:
        """For each sentence (eval mode): the vector of each word, the log
        probabilities of its lexical entries relative to the best one and
        the result of `extra` for each word (None without `extra`), on the
        CPU; None for a sentence longer than the encoder's input
        (max_subwords subwords in all, not cut short).  `extra`: a function
        of the vectors of the words of a batch (batch, words, hidden) on the
        device, to a tensor (batch, words, ...), e.g. another classifier of
        the words.  The classifiers run on the whole batch, copied to the CPU
        at once (word by word on the device is slow)."""
        return self.tag_end(self.tag_start(sents, device, extra))

    @torch.no_grad()
    def tag_start(self, sents: list[list[str]], device,
                  extra: Callable[[torch.Tensor], torch.Tensor] | None = None) -> "_Tagging":
        """Starts `tag` on the device: the copies of the results to the CPU
        are queued without waiting for them, so the CPU can prepare the next
        batch (or finish the previous one) meanwhile; `tag_end` waits."""
        h, fits = self._vectors(sents, device, whole=True)
        logp = torch.log_softmax(self.head(h), -1)
        logp = logp - logp.max(-1, keepdim=True).values
        e = extra(h) if extra is not None else None
        out = [t.to("cpu", non_blocking=True) if t is not None else None for t in (h, logp, e)]
        event = None
        if device.type == "cuda":
            event = torch.cuda.Event()
        elif device.type == "mps":
            event = torch.mps.Event()
        if event is not None:
            event.record()
        return _Tagging(sents, fits, out, event)

    def tag_end(self, t: "_Tagging") -> list[tuple[torch.Tensor, torch.Tensor, torch.Tensor | None] | None]:
        """The results of `tag` started by `tag_start`."""
        if t.event is not None:
            t.event.synchronize()
        h, logp, e = t.out
        return [(h[b, :len(s)], logp[b, :len(s)], e[b, :len(s)] if e is not None else None)
                if fit else None
                for b, (s, fit) in enumerate(zip(t.sents, t.fits))]

    def vectors(self, sents: list[list[str]], device) -> torch.Tensor:
        """The vectors of the words, (batch, words, hidden), padded with those
        of <s>.  A sentence longer than the encoder's input (max_subwords) is
        an error."""
        h, fits = self._vectors(sents, device)
        _require_fit(sents, fits)
        return h

    def _vectors(self, sents: list[list[str]], device, whole: bool = False) -> tuple[torch.Tensor, list[bool]]:
        """The vectors of the words, (batch, words, hidden), padded with those
        of <s>, and whether each sentence fits in the encoder's input (see
        `_encode`)."""
        enc, fits = self._encode(sents, device, whole)
        h = self.encoder(input_ids=enc["input_ids"], attention_mask=enc["attention_mask"]).last_hidden_state
        return torch.gather(h.float(), 1, enc["first"].unsqueeze(-1).expand(-1, -1, h.size(-1))), fits

    def encode(self, sents: list[list[str]], device) -> dict:
        """Tokenize word sequences; `first[b, i]` is the subword index of
        word i (0 = padding).  A sentence longer than the encoder's input
        (max_subwords) is an error."""
        enc, fits = self._encode(sents, device)
        _require_fit(sents, fits)
        return enc

    def _encode(self, sents: list[list[str]], device, whole: bool = False) -> tuple[dict, list[bool]]:
        """`encode`, and whether each sentence fits in the encoder's input:
        each word has its first subword in it, or with `whole` all its
        subwords are in it.  One that does not is cut short (its last words
        have no subwords, or the last word only its first ones)."""
        enc = self.tokenizer(sents, is_split_into_words=True, truncation=True,
                             max_length=self.max_subwords, padding=True, return_tensors="pt")
        first = torch.zeros(len(sents), max(map(len, sents)), dtype=torch.long)
        fits = []
        for b in range(len(sents)):
            seen = set()
            for t, w in enumerate(enc.word_ids(b)):
                if w is not None and w not in seen:
                    seen.add(w)
                    first[b, w] = t
            fits.append(not enc.encodings[b].overflowing if whole else len(seen) == len(sents[b]))
        return {"input_ids": enc["input_ids"].to(device),
                "attention_mask": enc["attention_mask"].to(device),
                "first": first.to(device)}, fits

    def fits(self, sents: list[list[str]], batch_size: int = 1024) -> list[bool]:
        """Whether each sentence fits in the encoder's input (each word has
        its first subword in it; see `encode`)."""
        out = []
        for k in range(0, len(sents), batch_size):
            batch = sents[k:k + batch_size]
            enc = self.tokenizer(batch, is_split_into_words=True, truncation=True, max_length=self.max_subwords)
            out.extend(len({w for w in enc.word_ids(b) if w is not None}) == len(s) for b, s in enumerate(batch))
        return out

    def forward(self, input_ids, attention_mask, first):
        h = self.encoder(input_ids=input_ids, attention_mask=attention_mask).last_hidden_state
        h = torch.gather(h, 1, first.unsqueeze(-1).expand(-1, -1, h.size(-1)))
        return self.head(self.dropout(h))  # (batch, words, labels)

    def save(self, dir: Path):
        """Into the directory `dir`, without the files of another model's
        classifiers of its words (those of pos.EnjuPosClassifier) there."""
        dir.mkdir(parents=True, exist_ok=True)
        for name in ("pos_head.pt", "pos_labels.json", "pos_config.json"):
            (dir / name).unlink(missing_ok=True)
        self.encoder.save_pretrained(dir / "encoder", state_dict=saved_state(self.encoder.state_dict()))
        config = dir / "encoder" / "config.json"  # says the model's dtype, not the saved one
        config.write_text(json.dumps({**json.loads(config.read_text()), "dtype": "bfloat16"}, indent=2) + "\n")
        self.tokenizer.save_pretrained(dir / "encoder")
        torch.save(saved_state(self.head.state_dict()), dir / "head.pt")
        (dir / "labels.json").write_text(json.dumps(self.labels, ensure_ascii=False, indent=0))
        (dir / "tagger.json").write_text(json.dumps({"max_subwords": self.max_subwords}) + "\n")

    @classmethod
    def load(cls, dir: Path) -> "Supertagger":
        dir = Path(dir)
        if not (dir / "labels.json").is_file() or not (dir / "head.pt").is_file():
            what = ("no such directory" if not dir.exists() else "not a directory" if not dir.is_dir()
                    else "a disambiguation model, not a supertagger" if (dir / "forest_model.pt").exists()
                    else "not a supertagger (no labels.json and head.pt)")
            raise ValueError(f"{dir}: {what}")
        labels = json.loads((dir / "labels.json").read_text())
        # (a supertagger without tagger.json has the defaults)
        c = json.loads((dir / "tagger.json").read_text()) if (dir / "tagger.json").exists() else {}
        model = cls(str(dir / "encoder"), labels, **c)
        model.head.load_state_dict(torch.load(dir / "head.pt", map_location="cpu"))  # cast to float32
        return model


def _require_fit(sents: list[list[str]], fits: list[bool]):
    for s, fit in zip(sents, fits):
        if not fit:
            raise ValueError(f"sentence too long for the encoder: {len(s)} words")


class _Tagging:
    """A batch being tagged (see Supertagger.tag_start)."""

    __slots__ = ("sents", "fits", "out", "event")

    def __init__(self, sents, fits, out, event):
        self.sents, self.fits, self.out, self.event = sents, fits, out, event
