#!/bin/sh
# Gold predicate-argument structures of a part of a treebank (wsj-dev ...),
# built along the gold derivations made by enju3-devel (see tools/README.md).
#
# usage: tools/eval/gold_pas.sh HPSGBANK PART GRAMMAR
#   PART   the name of the files (wsj-dev: HPSGBANK/wsj-dev.*)
#   reads  HPSGBANK/PART.tokens, HPSGBANK/PART.gold.trees, HPSGBANK/PART.unknown.tfs
#          (enju-devel training-data), and GRAMMAR (the grammar.toml of the grammar with its
#          templates, made by enju-devel grammar)
#   writes HPSGBANK/PART.gold.pas, and HPSGBANK/gold-PART/ (the grammar used)
#
# A word of a gold derivation whose lexical entry is not among the grammar's
# templates (dropped by lexrefine as rare; "UNK" in PART.tagged.jsonl) has a
# template of its own, UNK.ID.N, in PART.unknown.tfs.  These templates go
# only into a copy of the grammar used here, not to the parser, so that every
# derivation has gold semantics.
set -e

E=$(cd "$(dirname "$0")/../.." && pwd)   # the repository
H=$(cd "$1" && pwd); N=$2
[ -n "$3" ] || { echo "usage: $0 HPSGBANK PART GRAMMAR" >&2; exit 1; }
GT=$(cd "$(dirname "$3")" && pwd)/$(basename "$3")
GD=$(dirname "$GT")
G=$H/gold-$N
mkdir -p "$G"

# The grammar with the templates added (other files from GRAMMAR's directory).
T=$(sed -n 's/^templates = "\(.*\)"$/\1/p' "$GT")
[ -n "$T" ] || { echo "$GT names no templates" >&2; exit 1; }
cat "$GD/$T" "$H/$N.unknown.tfs" > "$G/templates.tfs"
sed -e "s|^types = \"|types = \"$GD/|" \
    -e "s|^rules = \"|rules = \"$GD/|" \
    -e "s|^templates = \".*\"|templates = \"templates.tfs\"|" \
    "$GT" > "$G/grammar.toml"

(cd "$E" && cargo run -q --release -p enju-output --example semantics -- "$G/grammar.toml" \
    "$H/$N.tokens" "$H/$N.gold.trees" - --pas-out "$H/$N.gold.pas" --quiet)
