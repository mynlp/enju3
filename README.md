# Enju 3

Enju is a parser for English based on Head-driven Phrase Structure Grammar
(HPSG).  It parses text into phrase structures and predicate-argument
structures: who did what to whom, including the logical subjects and
objects in passives, relative clauses, control and raising constructions,
coordination and other long-distance dependencies.  These are useful for
applications such as information extraction, question answering and the
analysis of text in linguistics and the biomedical domain.

Enju 3 is a reimplementation of
[Enju 2](https://github.com/mynlp/enju): it has the same grammar and output
formats, and a neural supertagger and disambiguation model in place of the
old probabilistic models.  The parser is written in Rust and the models in
Python (PyTorch).

## Example

With Enju 3 built and a model downloaded (see [Building](#building) and
[Models](#models)):

```sh
cd python
printf "He runs the company.\nThe company that he runs is small.\n" | \
    uv run enju parse --one-per-line --model ../models/wsj-genia-brown
```

```
ROOT	ROOT	ROOT	ROOT	-1	ROOT	ROOT	runs	run	VBZ	VB	1
runs	run	VBZ	VB	1	verb_arg12	ARG1	He	he	PRP	PRP	0
runs	run	VBZ	VB	1	verb_arg12	ARG2	company	company	NN	NN	3
the	the	DT	DT	2	det_arg1	ARG1	company	company	NN	NN	3

ROOT	ROOT	ROOT	ROOT	-1	ROOT	ROOT	is	be	VBZ	VB	5
The	the	DT	DT	0	det_arg1	ARG1	company	company	NN	NN	1
that	that	WDT	WDT	2	relative_arg1	ARG1	company	company	NN	NN	1
runs	run	VBZ	VB	4	verb_arg12	ARG1	he	he	PRP	PRP	3
runs	run	VBZ	VB	4	verb_arg12	ARG2	company	company	NN	NN	1
is	be	VBZ	VB	5	verb_arg12	ARG1	company	company	NN	NN	1
is	be	VBZ	VB	5	verb_arg12	ARG2	small	small	JJ	JJ	6
small	small	JJ	JJ	6	adj_arg1	ARG1	company	company	NN	NN	1
```

Each line is a relation: a predicate word (its surface form, base form, POS
tags and position), the type of the predicate and the label of the
argument, and the argument word.  In both sentences, "he" is the subject
(`ARG1`) and "company" the object (`ARG2`) of "run", although in the second
"company" is the head of a relative clause.  The XML output has the phrase
structures too.  See [docs/output-formats.md](docs/output-formats.md) and,
for more constructions, [docs/output-examples.md](docs/output-examples.md).

## Features

- Deep analysis: phrase structures (trees with HPSG schemas and heads) and
  predicate-argument structures, with the feature structures (signs) of
  the phrases and words if wanted.
- Input: running text (split into sentences and tokenized), a sentence per
  line, or tokenized sentences.
- Output: predicate-argument relations, XML (the input text with tags),
  stand-off (the tags with their byte offsets in the input, for merging
  with other annotations such as named entities) and JSON; the n best
  parses; a fragmental parse for a sentence without a parse.
- Models for newswire (the WSJ), biomedical text (GENIA) and fiction and
  other genres (Brown), and their combinations.
- A web page to parse sentences and look at their trees, signs and
  predicate-argument relations (`enju serve`), and a Python API.
- The tools to make the grammar and the training data from the Penn
  Treebank ([enju3-devel](https://github.com/mynlp/enju3-devel)) and to
  train the models, so a model can be trained for another treebank.

The accuracy and the speed of the models are in the
[model card](https://huggingface.co/mynlp/enju3).

## Building

Requirements: Rust 1.88 or later, Python 3.12 or later and [uv](https://docs.astral.sh/uv/).

```sh
cargo build --release --examples   # the semantics example is used in the evaluation
cargo test --release
cd python && uv sync          # builds the Python bindings too
uv run --with pytest pytest tests
```

On Linux, `uv sync` installs the PyTorch of PyPI, built for CUDA 13, which
needs an NVIDIA driver for CUDA 13 (580 or later; `nvidia-smi` shows the
CUDA version the driver supports).  Choose another build with an extra:

| | |
|---|---|
| `uv sync --extra cu126` | PyTorch for CUDA 12.6, for a driver for CUDA 12 (525 or later) |
| `uv sync --extra cpu` | PyTorch for the CPU only (smaller), for a machine without an NVIDIA GPU |

`uv run` syncs the environment again: give it the same extra
(`uv run --extra cu126 enju ...`) or run it with `--no-sync`.  With a driver
too old for the PyTorch installed, `enju` warns that it cannot use the GPU
and runs on the CPU, much slower.  On macOS no extra is needed (the GPU is
used through MPS).

## Models

Parsing needs a trained model: a directory with the disambiguation model,
its supertagger (`MODEL/tagger`) and its grammar (`MODEL/grammar`).  The
models are in the Hugging Face repository
[mynlp/enju3](https://huggingface.co/mynlp/enju3), one directory each, by
the treebanks they are trained on:

| model | training data | WSJ 23 | GENIA | Brown |
|---|---|---|---|---|
| `wsj` | the WSJ part of the Penn Treebank (sections 02-21) | 94.31 | 87.29 | 89.79 |
| `wsj-genia` | the WSJ and the GENIA treebank (biomedical abstracts) | 94.34 | 90.32 | 89.61 |
| `wsj-brown` | the WSJ and the Brown part of the Penn Treebank (fiction and other genres) | 94.45 | 87.40 | 91.64 |
| `wsj-genia-brown` | all three | 94.51 | 90.53 | 91.69 |

The numbers are the labeled F1 of the predicate-argument relations on the
final test parts, parsing the text of the treebank's sentences one per
line (`--one-per-line`) with the default settings otherwise.  Each model
parses 434-467 sentences per second on one NVIDIA A100 GPU (without
loading the model); see the
[model card](https://huggingface.co/mynlp/enju3) for the details.

Download one with its directory name (each is about 260 MB):

```sh
cd python
uv run hf download mynlp/enju3 --include "wsj-genia-brown/*" --local-dir ../models
```

and give `--model ../models/wsj-genia-brown` to `enju`.  To train a model,
see [python/README.md](python/README.md).

## Parsing

```sh
cd python
echo "John has a dog that barks loudly." | \
    uv run enju parse --model ../models/wsj-genia-brown
```

```
ROOT	ROOT	ROOT	ROOT	-1	ROOT	ROOT	has	have	VBZ	VB	1
has	have	VBZ	VB	1	verb_arg12	ARG1	John	john	NNP	NNP	0
has	have	VBZ	VB	1	verb_arg12	ARG2	dog	dog	NN	NN	3
...
```

Input is running text in UTF-8 (as is the output), split into sentences
and tokenized in the Penn Treebank style; `--one-per-line` takes a sentence per line, and
`--tokenized` (`-nt`) a tokenized sentence per line (words separated by
spaces).  The output is in one of Enju 2's formats: predicate-argument
relations (`-d`, the default), XML (`-xml`) or stand-off (`-so`, the XML tags
with their byte offsets in the input); or in JSON (`-json`, the XML as a line
of JSON per sentence), or the JSON with the signs (the feature structures) of
the phrases and words (`--format sign`).  See
[docs/output-formats.md](docs/output-formats.md).  `-N n` gives the n best
parses.  A sentence without a parse gets a fragmental parse.  `--help` lists
the options.

From Python:

```python
from enju import EnjuOptions, EnjuPipeline

p = EnjuPipeline("MODEL")   # (options=EnjuOptions(...): the settings of parsing;
                            #  EnjuOptions(signs=True): also the signs, .sign)
for r in p.parse_text("John runs. Mary walks."):
    print(r.status, [(w.surface, w.base, w.pos) for w in r.words])
    print(r.parses[0].dep)          # also .xml, .so, .json, .relations, .score
p.parse_tokens([["John", "runs", "."]])
```

To parse sentences in a web browser and see their trees, the signs of their
phrases and words (as attribute-value matrices: click a node) and their
predicate-argument relations:

```sh
uv run enju serve --model MODEL
# then open http://localhost:8000/
```

## Documentation

- [docs/usage.md](docs/usage.md) — how to use Enju: the `enju` command and
  its options, the input, the web page (`enju serve`)
- [docs/output-formats.md](docs/output-formats.md) — the output formats and
  the meaning of every element and attribute
- [docs/output-examples.md](docs/output-examples.md) — the output for
  various constructions, by examples
- [docs/python-api.md](docs/python-api.md) — using Enju from Python: the
  pipeline, training and parsing with other grammars (`enju.core`), and the
  feature structures of the grammar (`enju_parser`)
- [docs/how-it-works.md](docs/how-it-works.md) — how Enju parses, and how
  its grammar and models are made
- [docs/grammar.md](docs/grammar.md) — the design of the English grammar:
  signs, schemas, lexical entries, predicate-argument structures
- [docs/grammar-format.md](docs/grammar-format.md) — the files of the grammar

## Repository layout

- `crates/tfs-core` — typed feature structures (Rust): type hierarchy,
  cells, quasi-destructive unification, copying out with a restrictor,
  quick check.
- `crates/tfs-text` — text formats: type definitions, feature structure
  descriptions, feature structure databases.
- `crates/hpsg-grammar` — grammar files: rules, macros, root condition.
- `crates/hpsg-parser` — CKY parser (packed chart, forests,
  k-best derivations) and semantics (the rules applied again to the full
  signs along a derivation), for any grammar of `hpsg-grammar`.
- `crates/enju-output` — the output of the Enju grammar:
  predicate-argument structures, XML, stand-off, JSON,
  predicate-argument relations.
- `crates/enju-py` — Python bindings of the parser (module `enju_parser`).
- `grammars/english/` — the Enju English grammar (the type hierarchy, the
  rules and the configuration; its lexical templates are extracted from a
  treebank by `enju3-devel` and come with each model), and test data.
  See [docs/grammar-format.md](docs/grammar-format.md).
- `python/` — the Python package `enju`: the text parsing pipeline, the
  supertagger and the disambiguation model (PyTorch), the `enju` command.
  See [python/README.md](python/README.md).
- `tools/` — evaluation.  See [tools/README.md](tools/README.md).

The training data (an HPSG treebank made from the Penn Treebank) and the
lexical templates of the grammar are made with Enju 3's grammar
development tools, the [enju3-devel](https://github.com/mynlp/enju3-devel)
repository.

## Enju 2

Enju 2, the previous version (C++ and LiLFeS, 2005-2010), is in the
[mynlp/enju](https://github.com/mynlp/enju) repository, with its fast
parser Mogura and its grammar development tools.  The differences of Enju
3 from it are in [docs/usage.md](docs/usage.md#differences-from-enju-2)
and [docs/output-formats.md](docs/output-formats.md#12-differences-from-enju-2).

## Troubleshooting

- *`enju` warns that it cannot use the GPU*: the NVIDIA driver is older than
  the CUDA of the PyTorch installed; install another build (see Building).
  Enju then runs on the CPU, more slowly.
- *A sentence takes very long or much memory*: the limits `-W` (words of a
  sentence), `-E` (edges of the chart), `--max-memory`, `--max-time` and
  `-C` stop it; such a sentence gets a fragmental parse or none.
- *The text is split into sentences wrongly*: give one sentence per line
  with `--one-per-line`, or tokenized sentences with `-nt`.
- *The output differs slightly between machines*: the encoder runs in
  bfloat16 on a GPU and in float32 on the CPU (`--bf16`, `--no-bf16`), and
  the scores differ a little between the two (and between devices), which
  changes the parses of a few sentences.  Use the same device and settings
  to compare results.

## How Enju 3 was made

Enju 3 was developed with [Claude Code](https://claude.com/claude-code), an
AI coding assistant by Anthropic: the code and the documentation were
written by Claude (Claude Opus 5.5) under the direction of Yusuke Miyao,
who decided the design of the reimplementation, the grammar and the models,
and reviewed the results.

## Citation

If you use Enju 3, please cite it (also in [CITATION.cff](CITATION.cff)):

> Yusuke Miyao. 2026. Enju 3: A reimplementation of the Enju HPSG parser.
> https://github.com/mynlp/enju3

```bibtex
@software{miyao2026enju3,
  author = {Yusuke Miyao},
  title  = {Enju 3: A reimplementation of the Enju HPSG parser},
  year   = {2026},
  url    = {https://github.com/mynlp/enju3}
}
```

For the grammar and the parsing models, see the related papers on Enju 2
(listed in [docs/usage.md](docs/usage.md#references)), for example:

- Yusuke Miyao and Jun'ichi Tsujii. 2008. Feature Forest Models for
  Probabilistic HPSG Parsing. Computational Linguistics. 34(1). pp. 35-80.

## License

Apache License 2.0 (see [LICENSE](LICENSE) and [NOTICE](NOTICE)).  The
English grammar is derived from Enju 2, Copyright (c) 2005-2010, Tsujii
Laboratory, The University of Tokyo, under the same license.
