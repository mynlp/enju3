# How Enju works

This document gives an overview of how Enju 3 parses a text, and of how its
grammar and models are made.  The details are in
[python/README.md](../python/README.md) (the pipeline and the models) and
in the README of the [enju3-devel](https://github.com/mynlp/enju3-devel) repository (the treebank and the
grammar).

## Parsing

```
text ─▶ sentences, words ─▶ supertagger ─▶ parser ─▶ disambiguation ─▶ semantics ─▶ output
        (NLTK)              (encoder:        (Rust:       model           (Rust)      (XML, -d,
                             lexical entries  CKY chart,  (scores the                  JSON ...)
                             and POS tags)    forest)     forest)
```

1. **Sentences and words.**  The text is split into sentences (NLTK's
   Punkt, with abbreviations and sentence starters learned from the WSJ
   sections 02-21, and some abbreviations added by hand; a line break also
   ends a sentence) and
   the sentences into words in the Penn Treebank style (NLTK), unless the
   input is given one sentence per line or tokenized.  A sentence-final
   period (or "?" or "!") is not given to the parser, as in the treebank.
2. **Supertagger.**  A pretrained encoder (`roberta-base` by default) with
   a classifier over the lexical entries of the grammar gives, for each
   word, the probabilities of its lexical entries; those within a beam of
   the best (`--beta`: at least B times its probability) are the word's
   candidates.  A second classifier on the same encoder gives the POS tags,
   and the base forms are computed from the words and their tags
   (lemminflect).
3. **Parser.**  A CKY parser (Rust) builds a packed chart from the
   candidates with the schemas of the grammar, by unification of typed
   feature structures.  It parses with syntax only (the semantic features
   are restricted away), filters rule applications by a quick check of a
   few paths before unifying, and keeps in each cell of the chart only the
   best edges by their lexical scores (`--cell-beam-edges`).  The result is
   a forest of all the derivations of the sentence.  A sentence without a
   parse is parsed again with the next, wider beam of the supertagger.
4. **Disambiguation model.**  A log-linear model over the forest scores
   each lexical entry (by the supertagger) and each rule application (by a
   neural network over the word vectors of the spans, the categories of
   the daughters and the rule), and the best derivation is found exactly
   (Viterbi) on the forest.
5. **Semantics.**  The derivation is rebuilt with the full signs, and its
   predicate-argument structures are read from them.  If a rule
   application of the derivation fails with the full signs, the next best
   derivation is taken (`--max-tries`).  A sentence without any parse gets
   a fragmental parse, the best sequence of partial analyses.
6. **Output.**  The phrase structure, the HPSG attributes and the
   predicate-argument relations are written in the format asked for
   ([output-formats.md](output-formats.md)).

The neural models run on a GPU if there is one (CUDA or Apple's MPS); the
parser runs in other threads at the same time (`--threads`).

## The grammar and the models

```
Penn Treebank ─▶ HPSG treebank ─▶ lexical templates ─▶ grammar ─┐
                 (enju3-devel)    (enju3-devel)                 ├─▶ disambiguation model
                                  gold lexical entries ─▶ supertagger
                                  gold derivations ─────────────┘
```

- The grammar's types, schemas and lexical rules are written by hand
  (`grammars/english/`, see [grammar.md](grammar.md)).
- `enju3-devel` converts the trees of the Penn Treebank into HPSG
  derivations of this grammar: it adds heads, arguments, traces and
  control relations, and binarizes the trees; each tree is then turned
  into a derivation from the root down by inverse schemas.  The lexical
  entries at the leaves of the derivations, reduced to templates by
  inverse lexical rules, are the lexicon of the grammar.  The same can be
  done for the GENIA and Brown treebanks.
- The supertagger is trained on the gold lexical entries of the words.
- The disambiguation model is trained on the forests of the training
  sentences, made by the parser from the supertagger's candidates (with
  the gold entries added), to give the gold derivation a high
  probability; with `train-forest --finetune` (as for the released
  models), the encoder of the supertagger is trained with it.

A model is a directory with the disambiguation model, its supertagger
(`MODEL/tagger`) and its grammar with the templates (`MODEL/grammar`): it
has everything that `enju parse` needs.

## The code

| | |
|---|---|
| `crates/tfs-core`, `crates/tfs-text` | typed feature structures and their text formats |
| `crates/hpsg-grammar` | the grammar files: schemas, macros, the root condition |
| `crates/hpsg-parser` | the parser and the semantics (for any grammar of `hpsg-grammar`) |
| `crates/enju-output` | the output of the Enju grammar: its predicate-argument structures, XML, stand-off, JSON |
| `crates/enju-py` | the Python bindings (`enju_parser`) |
| `python/enju` | the pipeline, the supertagger, the disambiguation model, the `enju` command |
| `tools/` | evaluation |

Enju 2 had the same grammar, but its own logic programming language
(LiLFeS) for the feature structures, maximum entropy models for the
supertagger and the disambiguation model, and a separate POS tagger.
