# The Python package `enju`

`enju` (run with `uv run enju COMMAND`; `--help` for the options of each command):

| command | |
|---|---|
| `parse` | parse text (the whole pipeline; see the top-level README) |
| `serve` | a web page to parse sentences and see the results |
| `train`, `eval` | the supertagger |
| `train-pos` | a POS classifier on the supertagger's encoder |
| `make-forests`, `train-forest`, `decode-forest` | the disambiguation model |
| `train-punkt` | the parameters of the sentence splitter (`enju/punkt.json`) |

## Pipeline

Text is split into sentences (NLTK's Punkt, with parameters learned from the
WSJ sections 02-21: `enju/punkt.json`; a line break also ends a sentence) and
tokenized in the Penn Treebank style (NLTK); a sentence-final period (or ? !) is not given to the parser, as in the
treebank the models are trained on.  The supertagger, a pretrained encoder
(`roberta-base` by default) with a classifier over the lexical entries
(template names with lexical rules, as in the model's `grammar/templates.tfs`),
gives the candidate entries of each word, those with p >= beta * p(best); a
POS classifier on the vectors of the same encoder (`enju/pos.py`) gives POS
tags, from which lemminflect gives base forms
(`enju_parser.enju.enju_base_form`, the same as in making the training
data).  The parser (Rust, through `enju_parser`) parses with the
candidates into a packed forest; the disambiguation model scores its links,
and the parser takes the best derivation whose semantics can be built, and
writes the output.

- The beam is a list of widths (`--beta`, default 0.01,0.001,0.0001): a
  sentence without a parse is parsed again with the next, wider beam.
- A sentence still without a parse gets a fragmental parse: the sequence of
  edges covering it with the best sum of scores, each fragment costing
  `--fragment-penalty` (default 2; `--no-fragments` to turn it off).
- If the semantics of the best derivation cannot be built (the parser does
  not see the features it restricts away, such as CONT), the failing rule
  application is dropped and the next best derivation is taken
  (`--max-tries`).
- Models are saved in bfloat16 (half the size, the same accuracy) and
  loaded in float32; the encoder runs in bfloat16 on a GPU (`--no-bf16`:
  float32) and in float32 on the CPU, where bfloat16 is slower (`--bf16`).
- Batch mode (default) reads the whole input and processes `--batch-size`
  sentences together; `--stream` processes the input as it comes (a line
  at a time) and writes each result at once.

## The disambiguation model

A log-linear model (CRF) over the packed forest.  The score of a derivation is
the sum of the scores of its links: a lexical entry is scored by the
supertagger's log probability, a rule application by an MLP over the vectors
of the mother's and daughters' spans, the embeddings of the edges' categories
(their quick check vectors) and the rule.  The scores depend only on the
positions, categories and words, so log Z (inside algorithm) and the best
derivation (Viterbi) are computed exactly on the forest.

By default the supertagger is frozen and the word vectors are computed once
(`make-forests`).  With `train-forest --finetune` the encoder and the classifier
are trained too (with the supertagger's loss on the gold entries added); the
model then has its own supertagger (`MODEL/tagger`), and `parse` needs no
`--tagger`.  All computation is on the one device chosen by `--device`
(`--autocast-bf16` computes the encoder in bfloat16, for CUDA).

## Training

The training data is JSON lines (`enju/data.py`), for any grammar (in Python,
`enju.core`: see `docs/python-api.md`): the supertagger's, `{"words": [...],
"templates": [...]}` (and for the POS classifier of the Enju pipeline,
`"pos": [...]`), and the disambiguation model's, `{"words": [...], "tree":
"..."}` (the gold derivations).  For the Enju grammar, it is the WSJ part of
the Penn Treebank converted into an HPSG treebank with Enju 3's grammar
development tools (the `enju3-devel` repository, `enju-devel training-data`;
see its README), for each part of the treebank (`wsj-train`: sections 02-21,
`wsj-dev`: 22, `wsj-test`: 23 for the final test): `PART.tagged.jsonl`,
`PART.treebank.jsonl` and, for the evaluation, `PART.tokens` (`word TAB base
TAB POS`), `PART.gold.trees` and `PART.unknown.tfs`.  `--train` and `--dev`
take several files (e.g. the parts of GENIA and Brown, made the same way).
Below, `W` is the directory of the converted treebank, `M` that of the
models, `G` the grammar with the templates extracted from the same treebank
(its `grammar.toml`, made by `enju-devel grammar`) and `E` the repository.

```sh
st() { uv run enju "$@"; }
T=$M/tagger; F=$M/model

# 1. the supertagger, and its evaluation on the development part
st train --train $W/wsj-train.tagged.jsonl --dev $W/wsj-dev.tagged.jsonl --out $T --epochs 6
st eval --model $T --data $W/wsj-dev.tagged.jsonl

# 2. the forests: candidate lexical entries (training: beta 0.001 and the gold
#    entries; development: the beam used), parsing, and the word vectors; the
#    training part in pieces of 2,500 sentences (wsj-train.K)
awk -v o=$W/wsj-train '{print > (o "." int((NR - 1) / 2500) ".jsonl")}' $W/wsj-train.treebank.jsonl
for c in $W/wsj-train.[0-9]*.jsonl; do
  st make-forests --grammar $G --tagger $T --data $c --out ${c%.jsonl}.forests.pt --beta 0.001
done
st make-forests --grammar $G --tagger $T --data $W/wsj-dev.treebank.jsonl --out $W/wsj-dev.forests.pt \
    --beta 0.01 --no-add-gold

# 3. the disambiguation model, the encoder trained too (four pieces in memory
#    at a time); then the POS classifier on its encoder
st train-forest --finetune --train $W/wsj-train.*.forests.pt --buffer-files 4 \
    --dev $W/wsj-dev.forests.pt --out $F --epochs 3 --grammar $G
st train-pos --model $F/tagger --train $W/wsj-train.tagged.jsonl --dev $W/wsj-dev.tagged.jsonl
```

The pieces of the training part can be made into forests in parallel.  A
file of forests names the supertagger that made them (by its path:
`train-forest` loads it from there, so it stays where it was): `train-forest` and
`decode-forest` take only forests of the labels of the model's supertagger.
A supertagger saved into the directory of another one (training it again)
has no POS classifier until `train-pos` runs again on it.  A sentence
longer than the encoder's input is left out (its count is printed).
Training into the directory of a model of the same kind replaces it (its
`epoch-N` too, when the first epoch is saved).
`eval` reports the supertagger's accuracy (`acc`), and for each beam width
how often the gold entry is kept and how many entries are kept on average
(`beamβ_recall`, `beamβ_avg`).  The settings of training (the dataclasses of
`enju/config.py`, and `EnjuPosConfig` of `enju/pos.py` for `train-pos`, with
their defaults) can be given in a configuration file, a TOML table for each
step (`[supertagger]`, `[pos]`, `[forests]`, `[forest_model]`), `--config FILE`:

```toml
[supertagger]
epochs = 6

[forests]
max_edges = 1_000_000

[forest_model]
finetune = true
epochs = 3
```

and each of them as an option of its command (`--epochs`, `--no-finetune`;
see `--help`), which overrides the file.  The settings used are saved with
the model (`train_config.json`).  The words of the data are the characters of the text (brackets are not
written `-LRB-` and the like), but for the Penn Treebank's quotes of two
characters, which are given to the encoder as the character they stand for
(`enju/preprocess.py`, `enju_encoder_word`), in training and parsing alike.

The parameters of the sentence splitter (`enju/punkt.json`: abbreviations,
collocations and sentence starters) are learned from the text of the
training part, without its sentence boundaries (some abbreviations that the
WSJ text does not teach, such as months and titles, are added to them in
`enju/preprocess.py`, `ABBREVIATIONS`), where `$W/wsj-train.txt` is
the sentences of WSJ 02-21 (made by `enju-devel text`):

```sh
st train-punkt --input $W/wsj-train.txt --tokenized --out enju/punkt.json
```

## Evaluation

Predicate-argument relations are compared with those built along the gold
derivations (`tools/eval/gold_pas.sh $W wsj-dev $G` writes
`$W/wsj-dev.gold.pas` from `$W/wsj-dev.gold.trees` and
`$W/wsj-dev.unknown.tfs`, made by `enju-devel training-data`), by labeled and
unlabeled F (`tools/eval/eval_pas.py`).
For parsing raw text, the sentences of the system are aligned with the gold
ones by their characters (`--sys-text`).  The text is the sentences of the
treebank, one per line (`$W/wsj-dev.txt`, made by `enju-devel text`):

```sh
st parse --model $F --one-per-line -so --input $W/wsj-dev.txt --output wsj-dev.so
python3 $E/tools/eval/so_to_input.py $W/wsj-dev.txt wsj-dev.so sys.tokens sys.trees sys.pas
python3 $E/tools/eval/eval_pas.py $W/wsj-dev.tokens $W/wsj-dev.gold.pas sys.tokens sys.pas --sys-text $W/wsj-dev.txt
```

On the gold tokens, `decode-forest` writes the best derivation of each
forest, and the `semantics` example of `crates/enju-output` (`cargo build
--release --examples`) builds their predicate-argument structures:

```sh
st decode-forest --model $F --data $W/wsj-dev.forests.pt --out wsj-dev.trees
$E/target/release/examples/semantics $G $W/wsj-dev.tokens wsj-dev.trees - --pas-out wsj-dev.pas --quiet
python3 $E/tools/eval/eval_pas.py $W/wsj-dev.tokens $W/wsj-dev.gold.pas $W/wsj-dev.tokens wsj-dev.pas
```
