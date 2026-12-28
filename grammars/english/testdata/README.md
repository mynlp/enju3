# Test data

The test data of the grammar and the parser, made by enju3-devel from 116
treebank trees written for the tests (`python/tests/data/trees.mrg` of
enju3-devel, not from the Penn Treebank): simple sentences with passives,
control and raising, coordination, relative clauses, a wh-question,
possessives, extraposition, parentheses, quotes and so on.

| file | |
|---|---|
| `templates.tfs` | the lexical templates extracted from the trees (no frequency thresholds) |
| `sentences.txt` | the sentences, one per line (the words separated by spaces) |
| `tokens.tsv` | the words: `word TAB base TAB POS TAB start TAB end` (byte offsets in the line), a blank line after each sentence |
| `trees.txt` | the gold derivations, one per line |
| `pas.txt` | the predicate-argument structures built along them |
| `expected.so`, `expected.xml`, `expected.json`, `expected.dep` | the parser's output for the gold derivations |

The tests load `../grammar.toml` with these templates.  To make the data again
(after a change of the grammar or of enju3-devel), from enju3-devel's
`python/` with this repository next to it and its examples built
(`cargo build --release --examples`):

```sh
uv run python tests/pipeline.py testdata
```

and the expected output, from this repository's root:

```sh
ENJU_UPDATE_EXPECTED=1 cargo test -p enju-output --test english output
```
