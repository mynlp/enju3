# How to use Enju

Enju is a syntactic parser for English.  Its grammar is based on
Head-driven Phrase Structure Grammar (HPSG), a linguistic theory of syntax.
Since Enju computes more detailed structures of sentences than CFG parsers,
it gives you various information such as predicate-argument structures, as
well as phrase structures.  For example, when Enju parses the sentence

> It's falling like a stone, said Danny Linger, a pit trader who was
> standing outside the London International Financial Futures Exchange.

you get the result that the subject of "said" is "Danny Linger" and its
complement is "it's falling like a stone", and that the subject of
"standing outside ..." is "pit trader".  These outputs are useful for NLP
applications such as information extraction, summarization, question
answering and machine translation, where the "meaning" of a sentence
matters.

Enju 3 is a reimplementation of Enju 2 with the same grammar and the same
output formats, and a neural supertagger and disambiguation model.  This
document is adapted from the Enju 2 manual ("How to use Enju", Tsujii
Laboratory, The University of Tokyo).

See also:

- [output-formats.md](output-formats.md): the output formats and the
  meaning of every attribute;
- [output-examples.md](output-examples.md): the output for various
  constructions;
- [python-api.md](python-api.md): using Enju from Python;
- [how-it-works.md](how-it-works.md): how Enju parses;
- [grammar.md](grammar.md): the design of the grammar;
- [grammar-format.md](grammar-format.md): the files of the grammar.

## Installation

See "Building" in the [README](../README.md).  The commands below are run
in the `python/` directory with `uv run enju ...` (or as `enju ...` in an
environment where the package is installed).

Parsing needs a trained model: a directory with the disambiguation model,
its supertagger (`MODEL/tagger`) and its grammar (`MODEL/grammar`).  See
"Models" in the [README](../README.md) for the trained models and how to
download them, and [python/README.md](../python/README.md) for how to train
one.  Below, `MODEL` is the directory of the model.

## Parsing text

Give the text to the standard input of `enju parse`.  For example, when the
file `RAWTEXT` contains

```
He runs the company.
The company that he runs is small.
```

run

```sh
enju parse --model MODEL < RAWTEXT > RESULTS
```

and the results are written to `RESULTS`:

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

Each line is a predicate-argument relation between two words.  For
instance, the second line means that there is an "ARG1" (logical subject)
relation between the predicate "runs" and the argument "He".  Note that
the same relations among "he", "runs" and "company" are obtained from the
two sentences, though their syntactic structures are different.

The default output is this set of predicate-argument relations.  You can
also get both the phrase structures and the predicate-argument relations
in an XML format, a stand-off format or a JSON format:

```sh
enju parse --model MODEL -xml < RAWTEXT > RESULTS
enju parse --model MODEL -so < RAWTEXT > RESULTS
enju parse --model MODEL -json < RAWTEXT > RESULTS
```

See [output-formats.md](output-formats.md) for the formats.

### Input

By default, the input is running text: it is split into sentences, and the
sentences into words in the Penn Treebank style.  A line break (LF, CR or
CRLF) also ends a sentence.  With `--one-per-line`, each line is a
sentence.  With `--tokenized` (`-nt`), each line is a sentence already
split into words, separated by spaces, in the Penn Treebank style (e.g.
`He does n't run .`).  The words are the characters of the text: a bracket
is `(`, not `-LRB-`, and a slash `/`, not `\/` (the escapes of the Penn
Treebank's files are not read; only its quotes of two characters, ` `` `
and `''`, are taken as quotes).  The input and the output are in UTF-8, whatever the
locale: input that is not UTF-8 is an error (with its byte offset; convert it
first, e.g. with `iconv`), and a byte order mark at its start is ignored.  Control characters (but tab, line feed and carriage return) are
taken as spaces, as XML does not allow them (and U+FFFE and U+FFFF as
U+FFFD); a zero width space (U+200B) and a byte order mark inside the text
(U+FEFF) are taken as spaces too (U+2002, of the same length in UTF-8).  The
offsets of the output stay those of the input.  The input is
read (and checked) before the model is loaded, except with `--stream`.

Enju assigns the POS tags itself (with the same neural encoder as the
supertagger); the input cannot have POS tags.  The sentence-final period
(or "?" or "!") is not given to the parser, as in the treebank that the
models are trained on.

### The output for each sentence

The output has one result for each sentence, in the order of the input.
A sentence that cannot be parsed as a whole gets a fragmental parse (a
sequence of partial analyses); one that cannot be parsed at all gets a
failure with its reason.  See [output-formats.md](output-formats.md#10-the-sentence-element-and-the-parse-status).
A sentence too long for the neural encoder (512 subwords, as for a
sentence with a very long word, e.g. a long URL) is an error (`text too
long for the encoder`), even if its number of words is within the limit
(`-W`).

The output, to a file or the standard output, is in UTF-8.  Messages (the
numbers of sentences parsed, and the time taken) are written to the
standard error.

### Options of `enju parse`

| option | |
|---|---|
| `--model MODEL` | the model (required) |
| `--grammar TOML` | the grammar (`grammar.toml`; default: `MODEL/grammar/grammar.toml`) |
| `--tagger DIR` | the supertagger, with its POS classifier (`enju train-pos`), for a model that does not have its own (a model trained with `train-forest --finetune` has one) |
| `-d`, `-xml`, `-so`, `-json` | the output format: predicate-argument relations (the default), XML, stand-off, JSON |
| `--format FORMAT` | the same: `dep`, `xml`, `so`, `json`, or `sign` (the JSON with the feature structures of the phrases and words) |
| `--input FILE` | the input file (default, or `-`: the standard input) |
| `--output FILE` | the output file (default, or `-`: the standard output); it is opened once the model is loaded (with the whole input read and checked first, but in the stream mode), so that an error before leaves an existing file as it was, and it cannot be the input |
| `--one-per-line` | each line is a sentence |
| `--tokenized`, `-nt` | each line is a tokenized sentence, the words separated by spaces |
| `--nbest N`, `-N N` | output the N best parses of each sentence (not with `-d`) |
| `--beta B1,B2,...` | the beam of the supertagger: the lexical entries of a word with a probability of at least B times that of its best entry are given to the parser.  A sentence with no parse is parsed again with the next, wider beam (default: `0.01,0.001,0.0001`) |
| `--max-sentence-length N`, `-W N` | the maximum number of words of a sentence (default: 200) |
| `--max-edges N`, `-E N` | the maximum number of edges of the chart (default: 50,000) |
| `--max-memory GB` | the memory for the feature structures of the parser, in GiB, less than 16 (default: 2) |
| `--max-time S` | the maximum parsing time of a sentence, in seconds (default: no limit); the result then depends on the speed of the machine |
| `--max-constituent-length N`, `-C N` | the maximum number of words of a phrase that neither starts nor ends the sentence (default: no limit); parsing time is then linear in the length of the sentence, but longer phrases inside the sentence cannot be built |
| `--cell-beam-edges N` | the beam of each cell of the chart: keep the edges at least as good as the N-th best of the cell by their inside scores (the best sum of the log probabilities of their lexical entries; ties kept).  A sentence with no parse in it is parsed with the next, wider beam of the supertagger (default: 8, faster than all edges with the same accuracy; 0: all edges) |
| `--cell-beam-width W` | also keep only the edges of a cell whose inside score is at most W below the best one (default: no limit) |
| `--no-fragments` | no fragmental parse for a sentence without a parse |
| `--fragment-penalty P` | the cost of each fragment of a fragmental parse (default: 2; at most 1e6) |
| `--max-tries N` | the number of derivations tried when the semantics of the best one cannot be built (default: 10) |
| `--stream` | process the input as it comes (a line at a time: a line break ends a sentence; lines end with LF or CRLF, as a line ending with CR alone is taken when the next LF or the end comes) and write each result at once; by default, the whole input is read first and the sentences are processed in batches |
| `--batch-size N` | the number of sentences processed together (default: 32, or 1 with `--stream`) |
| `--sort-window N` | the number of sentences sorted by length together, so that the batches of the encoder have little padding (default: 1024; not with `--stream`) |
| `--threads N` | the number of threads parsing sentences while the encoder and the disambiguation model run (default: 2, at most 256; 0: one step after another) |
| `--device DEVICE` | the device of the neural models (`cpu`, `cuda`, `mps`; default: the first available of `cuda`, `mps` and `cpu`) |
| `--bf16`, `--no-bf16` | run the encoder in bfloat16 or float32 (default: bfloat16 on a GPU, faster with the same accuracy; float32 on the CPU, where bfloat16 is slower) |

`enju parse --help` lists the options.  An option out of its range (e.g. a
negative number, or a beam over 1), a model, grammar, supertagger or input
that does not exist, an output file that cannot be made, or a device that
is not available is an error before anything is parsed.

## The web page

`enju serve` runs a web server with a page to parse sentences and see the
results:

```sh
enju serve --model MODEL
# then open http://localhost:8000/
```

On the page, you can type text (running text, one sentence per line, or
tokenized sentences), choose the number of parses (n-best), and see for
each sentence its phrase structure tree, the predicate-argument relations
(as a drawing and a table), and the output in the formats above (`-d`,
XML, stand-off and JSON).  Clicking a node of the tree shows its sign
(the HPSG feature structure) as an attribute-value matrix.

Options: `--model`, `--grammar`, `--tagger`, the settings of parsing
(`--beta`, `--max-tries`, `-W`, `-E`, `--max-memory`, `--max-time`, `-C`,
`--cell-beam-edges`, `--cell-beam-width`, `--no-fragments`, `--fragment-penalty`, `--bf16`, `--sort-window`, `--threads`)
and `--device` as for `enju parse` (but `--max-time` is 10 seconds by default, so that one sentence
does not hold up the server for long); `--host` (default: `127.0.0.1`) and `--port` (default: 8000).

The page gets its results from the server by a POST request to `/parse`
with a JSON body `{"text": TEXT, "mode": "text" | "lines" | "tokenized",
"nbest": N, "signs": true | false}` (`text` is required; the others
default to `"text"`, 1 and true; N is from 1 to 20); the answer is a JSON
object `{"sentences": [...], "left_out": N}` with the results of the
sentences: of the first 200 parses (sentences, or fewer with n-best), and of
those parsed within a minute; `left_out` is the number of the others.  The
ids are numbered from `s0` in each answer.  A request that is not such (or
is over 1 MiB) gets an error status with `{"error": MESSAGE}`.  The server handles one request at a time
and is meant for local use (it listens on `127.0.0.1` by default).

## Using Enju from Python

```python
from enju import EnjuOptions, EnjuPipeline

p = EnjuPipeline("MODEL")
# the settings of parsing (those of `enju parse`), e.g.
# EnjuPipeline("MODEL", options=EnjuOptions(betas=(0.01,), max_time=1.0))
for r in p.parse_text("John runs. Mary walks."):
    print(r.status, [(w.surface, w.base, w.pos) for w in r.words])
    print(r.parses[0].xml)          # also .dep, .so, .json, .relations, .score
p.parse_tokens([["John", "runs", "."]])
```

See [python-api.md](python-api.md).

## Training

Enju 3 has a supertagger (a pretrained encoder, `roberta-base` by default,
with a classifier over the lexical entries) and a disambiguation model (a
log-linear model over the parse forest).  They are trained on an HPSG
treebank made from the Penn Treebank by Enju 3's grammar development
tools.  The commands are:

| command | |
|---|---|
| `enju train`, `enju eval` | train and evaluate the supertagger |
| `enju train-pos` | train the POS classifier on the encoder of the supertagger |
| `enju make-forests`, `enju train-forest`, `enju decode-forest` | the disambiguation model |
| `enju train-punkt` | the parameters of the sentence splitter |

The settings of training are in a configuration file (`--config`, TOML)
and the options of each command.  See [python/README.md](../python/README.md)
for the steps, and [python-api.md](python-api.md) for training and parsing
with other grammars (`enju.core`).

## Differences from Enju 2

The `enju parse` command is like the `enju` command of Enju 2, with these
differences:

- A model must be given (`--model`).  There is no separate fast parser
  (`mogura`), and the models for other domains are not options (`-genia`,
  `-brown`) but models given with `--model` (trained with the data of the
  domains; see the [README](../README.md#models)).
- The input is plain text, or tokenized text with `-nt`.  The `-nt` of
  Enju 2 took POS-tagged text; Enju 3 always tags the words itself, and
  there are no options for an external POS tagger or stemmer (`-t`, `-m`,
  `-A`).
- New output formats: `-json` and `--format sign`.  The CoNLL format
  (`-conll`) is not available.
- The CGI server (`-cgi`) is replaced by the web page of `enju serve`.
- There is no LiLFeS: the options to load or run LiLFeS programs (`-l`,
  `-e`, `-i`, `-a`) and the environment variables (`ENJU_DIR`,
  `LILFES_PATH` etc.) do not exist.
- `-C` (the limit of the size of large constituents) is off by default
  (100 in Enju 2); `--max-memory` limits the memory of the parser.

## References

Enju 3 uses the grammar of Enju 2.  The grammar and the parser of Enju 2
are described in these papers (Enju 2 itself is in the
[mynlp/enju](https://github.com/mynlp/enju) repository).

The grammar and its development from the Penn Treebank:

- Yusuke Miyao, Takashi Ninomiya, and Jun'ichi Tsujii. 2004.
  Corpus-oriented Grammar Development for Acquiring a Head-driven Phrase
  Structure Grammar from the Penn Treebank. In Proceedings of IJCNLP-04.

Probabilistic models (feature forest models):

- Yusuke Miyao and Jun'ichi Tsujii. 2002. Maximum Entropy Estimation for
  Feature Forests. In Proceedings of HLT 2002.
- Yusuke Miyao and Jun'ichi Tsujii. 2005. Probabilistic Disambiguation
  Models for Wide-Coverage HPSG Parsing. In Proceedings of ACL-2005, pp.
  83-90.
- Takashi Ninomiya, Takuya Matsuzaki, Yoshimasa Tsuruoka, Yusuke Miyao and
  Jun'ichi Tsujii. 2006. Extremely Lexicalized Models for Accurate and Fast
  HPSG Parsing. In Proceedings of EMNLP 2006.
- Yusuke Miyao and Jun'ichi Tsujii. 2008. Feature Forest Models for
  Probabilistic HPSG Parsing. Computational Linguistics. 34(1). pp. 35-80.

Efficient parsing:

- Takashi Ninomiya, Yoshimasa Tsuruoka, Yusuke Miyao, and Jun'ichi Tsujii.
  2005. Efficacy of Beam Thresholding, Unification Filtering and Hybrid
  Parsing in Probabilistic HPSG Parsing. In Proceedings of IWPT 2005.
- Takuya Matsuzaki, Yusuke Miyao, and Jun'ichi Tsujii. 2007. Efficient
  HPSG Parsing with Supertagging and CFG-filtering. In Proceedings of
  IJCAI 2007.

Domain adaptation (GENIA):

- Tadayoshi Hara, Yusuke Miyao, and Jun'ichi Tsujii. 2007. Evaluating
  Impact of Re-training a Lexical Disambiguation Model on Domain
  Adaptation of an HPSG Parser. In Proceedings of IWPT 2007.

Conversion of the output into Penn Treebank-style trees and evaluation:

- Takuya Matsuzaki and Jun'ichi Tsujii. 2008. Comparative Parser
  Performance Analysis across Grammar Frameworks through Automatic Tree
  Conversion using Synchronous Grammars. In Proceedings of COLING 2008.
- Yusuke Miyao, Rune Saetre, Kenji Sagae, Takuya Matsuzaki, and Jun'ichi
  Tsujii. 2008. Task-Oriented Evaluation of Syntactic Parsers and Their
  Representations. In Proceedings of ACL-08:HLT.
