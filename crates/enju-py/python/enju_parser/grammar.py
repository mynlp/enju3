"""Copying a grammar: its grammar.toml and the files it names, into one
directory (for a model, which is distributed with the grammar whose lexical
templates its supertagger predicts)."""

import shutil
import tomllib
from pathlib import Path

# The keys of grammar.toml that name files (those of hpsg_parser's ConfigFile).
FILES = ("types", "templates", "rules")


def save_grammar(config: str | Path, out: str | Path, templates: str | Path | None = None) -> Path:
    """Copies the grammar of `config` (a grammar.toml) into the directory
    `out`, with the lexical templates of `templates` if given (instead of
    those `config` names); returns the new grammar.toml."""
    config, out = Path(config), Path(out)
    text = config.read_text()
    names = tomllib.loads(text)
    src = {k: config.parent / names[k] for k in FILES if k in names}
    if templates is not None:
        src["templates"] = Path(templates)
    if "templates" not in src:
        raise ValueError(f"{config} names no templates and none are given")
    out.mkdir(parents=True, exist_ok=True)
    lines = text.splitlines()
    # the file names are the top-level keys before the first table
    head = next((i for i, line in enumerate(lines) if line.startswith("[")), len(lines))
    pre = ["# The grammar with its lexical templates (copied by enju_parser.save_grammar).",
           "# Paths are relative to this file."]
    entries = []
    for k in FILES:
        name = f"{k}.tfs" if k != "rules" else "grammar.tfs"
        shutil.copyfile(src[k], out / name)
        entries.append(f'{k} = "{name}"')
    new = pre + [""] + entries + [""] + lines[head:]
    (out / "grammar.toml").write_text("\n".join(new).rstrip("\n") + "\n")
    return out / "grammar.toml"
