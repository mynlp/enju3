# Tools

## Training data

The training and evaluation data (an HPSG treebank made from the Penn
Treebank: gold lexical entries, derivations and tokens of each part of a
treebank, e.g. `wsj-train` and `wsj-dev`) and the lexical templates of the
grammar are made with Enju 3's grammar development tools, the `enju3-devel`
repository (see its README).

## Evaluation (`eval/`)

- `gold_pas.sh HPSGBANK PART GRAMMAR`: the gold predicate-argument
  structures of a part (`PART.gold.pas`, e.g. `wsj-dev.gold.pas`), built
  along the gold derivations (`.gold.trees`).  Words with `UNK` entries get their
  extracted templates (`.unknown.tfs`), in a copy of the grammar used
  only here, so that every derivation has gold semantics.
- `eval_pas.py`: labeled and unlabeled precision, recall and F of
  predicate-argument dependencies.  With `--sys-text`, the system's
  sentences (from its own preprocessing) are aligned with the gold ones.
- `so_to_input.py`: reads the parser's stand-off output (`enju parse
  --format so`) as tokens, derivations and predicate-argument structures,
  for `eval_pas.py --sys-text`.
- `pas_format.py`: reading the token and predicate-argument files, and
  precision, recall and F (shared by `eval_pas.py` and `analyze_errors.py`).
- `analyze_errors.py`: errors by cause (the gold derivation not in the
  forest, wrong lexical entries ...), and F by predicate type and label.
