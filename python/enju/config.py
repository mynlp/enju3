"""The settings of training: a dataclass for each step, with the defaults.

A configuration file (TOML) may set them, a table for each step:

    [supertagger]
    encoder = "roberta-base"
    epochs = 3

    [forests]
    beta = 0.001

    [forest_model]
    finetune = true

and the command line overrides them (`--epochs 5`; the options of each
command are made from the fields of its dataclass, see `add_arguments`).
The settings used are saved with the model (`train_config.json`).  Each
dataclass checks its settings (types and ranges) when it is made.
"""

import argparse
import dataclasses
import json
import math
import tomllib
import types
import typing
from dataclasses import dataclass
from pathlib import Path


@dataclass
class SupertaggerConfig:
    """Training the supertagger (`train_supertagger`, `enju train`)."""
    encoder: str = "roberta-base"  # a pretrained encoder (Hugging Face transformers): its name or directory
    epochs: int = 3
    batch_size: int = 32  # sentences
    lr: float = 3e-5  # of the encoder
    head_lr: float = 1e-3  # of the classifier
    weight_decay: float = 0.01
    warmup: float = 0.06  # the fraction of the steps with the learning rate rising linearly
    clip: float = 1.0  # the norm of the gradients clipped to
    dropout: float = 0.1  # of the words' vectors before the classifier
    max_subwords: int = 512  # the encoder's input, with its special tokens (saved with the model)
    seed: int = 1
    log_every: int = 100  # batches
    eval_batch_size: int = 64
    eval_betas: tuple[float, ...] = (0.1, 0.01, 0.001)  # the beams of the evaluation

    def __post_init__(self):
        check(self, encoder=(lambda x: x != "", "empty"), epochs=POSITIVE, batch_size=POSITIVE,
              lr=AT_LEAST_0, head_lr=OVER_0, weight_decay=AT_LEAST_0, warmup=FRACTION, clip=OVER_0,
              dropout=DROPOUT, max_subwords=POSITIVE, log_every=POSITIVE, eval_batch_size=POSITIVE,
              eval_betas=BETA)


@dataclass
class ForestsConfig:
    """Making the forests of the disambiguation model's data (`make_forests`,
    `enju make-forests`): for training data, a wide beam and the gold
    lexical entries; for development data, the beam of parsing (e.g. 0.01)
    without them.  The limits of the parser are wider than those of parsing
    text: the forests of training data are larger."""
    beta: float = 0.001  # the beam of the supertagger's lexical entries
    add_gold: bool = True  # the gold lexical entries added to them
    batch_size: int = 64  # sentences, of the supertagger
    max_sentence_length: int = 200  # words
    max_edges: int = 1_000_000
    max_memory: float = 8.0  # GiB of the parser's store
    max_time: float | None = None  # seconds of parsing a sentence
    max_constituent_length: int | None = None

    def __post_init__(self):
        check(self, beta=BETA, batch_size=POSITIVE, max_sentence_length=POSITIVE, max_edges=POSITIVE,
              max_memory=(lambda x: 0 < x < 16, "over 0 and under 16"), max_time=OVER_0,
              max_constituent_length=POSITIVE)

    def parse_options(self) -> dict:
        """The limits, as arguments of enju_parser.Parser (no cell beam)."""
        return {"max_sentence_length": self.max_sentence_length, "max_edges": self.max_edges,
                "max_memory": int(self.max_memory * 2**30), "max_seconds": self.max_time,
                "max_constituent_length": self.max_constituent_length,
                "cell_beam_edges": None, "cell_beam_width": None}


@dataclass
class ForestModelConfig:
    """Training the disambiguation model (`train_forest_model`, `enju
    train-forest`)."""
    epochs: int = 10
    batch_size: int = 32  # forests
    # the training files kept in memory at a time, shuffling the files and
    # the forests of the files in memory (0: all, shuffled together)
    buffer_files: int = 0
    lr: float = 1e-3
    hidden: int = 256  # of the link scores' MLPs
    dropout: float = 0.1
    lex_mlp: bool = False  # the supertagger's scores of lexical entries corrected by an MLP
    finetune: bool = False  # the supertagger's encoder and classifier trained too
    encoder_lr: float = 2e-5  # with finetune
    tag_weight: float = 1.0  # with finetune: the weight of the supertagger's loss
    autocast_bf16: bool = False  # with finetune: the encoder computed in bfloat16 (torch.autocast)
    weight_decay: float = 0.01
    warmup: float = 0.06  # with finetune: the fraction of the steps with the learning rates rising
    clip: float = 1.0  # the norm of the gradients clipped to
    unknown_template_score: float = -10.0  # the initial score of a lexical entry not among the supertagger's
    seed: int = 1
    eval_batch_size: int = 64  # forests, of the development data

    def __post_init__(self):
        check(self, epochs=POSITIVE, batch_size=POSITIVE, buffer_files=AT_LEAST_0, lr=OVER_0, hidden=POSITIVE,
              dropout=DROPOUT, encoder_lr=AT_LEAST_0, tag_weight=AT_LEAST_0, weight_decay=AT_LEAST_0,
              warmup=FRACTION, clip=OVER_0, eval_batch_size=POSITIVE)


# The ranges of settings (for `check`): a test and what it means.
POSITIVE = (lambda x: x >= 1, ">= 1")
OVER_0 = (lambda x: x > 0, "> 0")
AT_LEAST_0 = (lambda x: x >= 0, ">= 0")
FRACTION = (lambda x: 0 <= x <= 1, "from 0 to 1")
DROPOUT = (lambda x: 0 <= x < 1, ">= 0 and < 1")
BETA = (lambda x: 0 < x <= 1, "over 0, at most 1")


def check(config, **ranges):
    """Checks the settings of a dataclass instance: the type of each field
    (an int is taken for a float, a list for a tuple; not a bool for a
    number; a float finite) and the `ranges` of some, (test, description)
    (of each number of a tuple; None is not tested); ValueError if one is
    wrong."""
    where = type(config).__name__
    hints = typing.get_type_hints(type(config))
    for f in dataclasses.fields(config):
        value = getattr(config, f.name)
        if value is None and _optional(hints[f.name]):
            continue
        value = _checked(where, f.name, hints[f.name], value)
        setattr(config, f.name, value)
        if isinstance(value, tuple) and len(set(value)) < len(value):
            raise ValueError(f"{where}.{f.name}: {list(value)} has a number twice")
        test, what = ranges.get(f.name, (lambda x: True, ""))
        for x in value if isinstance(value, tuple) else (value,):
            if isinstance(x, float) and not math.isfinite(x):
                raise ValueError(f"{where}.{f.name}: {x!r} is not a finite number")
            if isinstance(x, int) and abs(x) >= 2**63:
                raise ValueError(f"{where}.{f.name}: {x!r} is too large")
            if isinstance(x, (int, float)) and not isinstance(x, bool) and not test(x):
                raise ValueError(f"{where}.{f.name}: {x!r} is not a number {what}")
            if isinstance(x, str) and not test(x):
                raise ValueError(f"{where}.{f.name}: {x!r} is {what}")


def _optional(hint) -> bool:
    return (isinstance(hint, types.UnionType) or typing.get_origin(hint) is typing.Union) \
        and type(None) in typing.get_args(hint)


# The tables of the configuration file (the enju command's have [pos] too,
# see `all_sections`).
SECTIONS = {"supertagger": SupertaggerConfig, "forests": ForestsConfig, "forest_model": ForestModelConfig}


def all_sections() -> dict[str, type]:
    """The tables of the configuration file of the enju command: SECTIONS
    and [pos] (of the Enju pipeline's POS classifier, pos.EnjuPosConfig)."""
    from .pos import EnjuPosConfig
    return {**SECTIONS, "pos": EnjuPosConfig}


def load_config(path: str | Path | None, sections: dict[str, type] | None = None) -> dict[str, dict]:
    """The tables of a configuration file (TOML; only those of `sections`,
    default `all_sections()`, with the settings of their dataclasses), by
    name; empty without a file."""
    if path is None:
        return {}
    sections = sections if sections is not None else all_sections()
    try:
        with open(path, "rb") as f:
            data = tomllib.load(f)
    except OSError as e:
        raise ValueError(f"{path}: {e.strerror}") from None
    except UnicodeDecodeError as e:
        raise ValueError(f"{path}: not UTF-8 at byte {e.start}: {e.reason}") from None
    except tomllib.TOMLDecodeError as e:
        raise ValueError(f"{path}: {e}") from None
    for name, table in data.items():
        if name not in sections or not isinstance(table, dict):
            tables = ", ".join(f"[{s}]" for s in sections)
            raise ValueError(f"{path}: [{name}]: not one of {tables}" if isinstance(table, dict) else
                             f"{path}: {name}: a setting outside the tables {tables}")
        unknown = sorted(set(table) - {f.name for f in dataclasses.fields(sections[name])})
        if unknown:
            raise ValueError(f"{path}: [{name}]: unknown settings {', '.join(unknown)}")
    return data


def make(cls, *settings: dict | None):
    """An instance of the dataclass `cls` with the settings (later ones
    override earlier ones; None values are left out), checked (see
    `check`)."""
    values = {}
    for s in settings:
        values.update({k: v for k, v in (s or {}).items() if v is not None})
    names = {f.name for f in dataclasses.fields(cls)}
    for k in values:
        if k not in names:
            raise ValueError(f"{cls.__name__}: unknown setting {k}")
    return cls(**values)


def _checked(where: str, name: str, hint, value):
    """The value of a setting of type `hint` (an int as a float, a list as
    a tuple); ValueError if it is not of the type."""
    base = _base_type(hint)
    number = lambda x: isinstance(x, (int, float)) and not isinstance(x, bool)
    if base is tuple:
        if not isinstance(value, (list, tuple)) or not all(number(x) for x in value):
            raise ValueError(f"{where}.{name}: a list of numbers, not {value!r}")
        return tuple(float(x) for x in value)
    if base is float and number(value):
        return float(value)
    if not isinstance(value, base) or (base is int and isinstance(value, bool)):
        a = "an" if base.__name__[0] in "aeiou" else "a"
        raise ValueError(f"{where}.{name}: {a} {base.__name__}, not {value!r}")
    return value


def _base_type(hint):
    """The type of a field (the X of `X | None`; tuple for `tuple[...]`)."""
    if isinstance(hint, types.UnionType) or typing.get_origin(hint) is typing.Union:
        hint = next(a for a in typing.get_args(hint) if a is not type(None))
    return typing.get_origin(hint) or hint


def add_arguments(parser: argparse.ArgumentParser, cls):
    """An option for each field of the dataclass `cls` (`--batch-size`),
    default None (the configuration's or the dataclass's value)."""
    group = parser.add_argument_group(f"settings ({cls.__name__}; also in the configuration file)")
    for f in dataclasses.fields(cls):
        flag = "--" + f.name.replace("_", "-")
        base = _base_type(typing.get_type_hints(cls)[f.name])
        default = f" (default: {f.default})"
        if base is bool:
            group.add_argument(flag, action=argparse.BooleanOptionalAction, default=None, help=default)
        elif base is tuple:
            group.add_argument(flag, type=float, nargs="+", default=None, help=default)
        else:
            group.add_argument(flag, type=base, default=None, help=default)


def from_arguments(args: argparse.Namespace, cls, section: str):
    """The settings of `cls`: those of the configuration file `args.config`
    (its table `section`, see `load_config`), overridden by the options of
    `add_arguments`."""
    path = getattr(args, "config", None)
    table = load_config(path).get(section)
    try:
        base = make(cls, table)
    except ValueError as e:
        raise ValueError(f"{path}: [{section}] {e}") from None
    given = {f.name: getattr(args, f.name, None) for f in dataclasses.fields(cls)}
    return make(cls, dataclasses.asdict(base), given)


def save_config(path: Path, config) -> None:
    """The settings used (a dataclass), as JSON."""
    path.write_text(json.dumps(dataclasses.asdict(config), indent=1) + "\n")
