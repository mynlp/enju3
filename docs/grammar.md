# The Enju English grammar

This is a short introduction to the design of the grammar of Enju: what a
sign is, the schemas and principles that combine signs, the lexical
entries, and the predicate-argument structures that the parser outputs.
The files of the grammar and their syntax are described in
[grammar-format.md](grammar-format.md); the grammar itself is in
`grammars/english/` (`types.tfs`, `grammar.tfs`, `grammar.toml`).

The grammar is that of Enju 2, based on Head-driven Phrase Structure
Grammar (HPSG; Pollard and Sag 1994).  It is lexicalized: a few general
rules (schemas) and several thousand lexical entries, which are extracted
from the Penn Treebank (see the [enju3-devel](https://github.com/mynlp/enju3-devel) repository) and come with
each model.

## Signs

Words and phrases are signs, typed feature structures (`hpsg_sign`).  Their
main features:

```
hpsg_sign
  PHON       the words (a list of strings)
  SYNSEM     hpsg_synsem
    LOCAL      hpsg_local
      CAT        hpsg_cat
        HEAD       the part of speech and its features (hpsg_verb: VFORM, AUX, INV;
                   hpsg_noun: CASE, NFORM; hpsg_prep: PFORM; ...), and for all heads
                   AGR, MOD (what it modifies), POSTHEAD (whether it follows what it modifies),
                   TYPE (the kind of modifier or predicative use: the `type` attribute)
        VAL        the arguments still to be found
          SUBJ       the subject (none or one)
          COMPS      the complements (a list)
          SPR        the specifier (a determiner; spr_* types)
          SPEC       what a specifier specifies (none or one)
          CONJ       the conjuncts still to be found (coordination)
      CONT       the semantics
        HOOK       the relation of the phrase's semantic head
        XARG       the relation of its external argument (the subject)
        RELS       the relations of the words (the predicate-argument structures)
    NONLOCAL   long-distance dependencies
      INHER      the dependencies passed up: SLASH (a gap), REL (a relative
                 pronoun), F_REL (a free relative), QUE (wh-words)
      TO_BIND    those bound at the mother of this sign
  LEX_SPEC   the lexical entry of the word (in a word's sign; for building
             predicate-argument structures)
  DTRS       the daughters (in a phrase's sign)
```

Values with at most one element (SUBJ, SPEC, MOD, SLASH, REL, F_REL) are
`none` or `some & ELEM\X`.  SPR has its own types, which also say whether
the specifier has been expressed (`spr_saturated`, `spr_unsaturated`,
`spr_exp`, ...).

The parser does not see CONT, PHON, DTRS and LEX_SPEC (`restrict` in
`grammar.toml`): it parses with syntax only, and the semantics is built on
the derivation chosen.

## Schemas and principles

A phrase is made of one or two daughters by a schema (`grammar.tfs`).  The
Enju grammar has nine binary and three unary schemas:

| schema | the daughters | example |
|---|---|---|
| `subj_head_schema` | subject, head | [*John*] [*runs*] |
| `head_comp_schema` | head, complement | [*read*] [*a book*] |
| `spec_head_schema` | specifier, head | [*a*] [*book*] |
| `head_mod_schema` | head, modifier | [*runs*] [*fast*] |
| `mod_head_schema` | modifier, head | [*red*] [*book*] |
| `filler_head_schema` | filler, head with a gap | [*what*] [*did you read*] |
| `head_relative_schema` | head, relative clause | [*the book*] [*that I read*] |
| `coord_left_schema` | left conjunct, the rest | [*John*] [*and Mary*] |
| `coord_right_schema` | conjunction, right conjunct | [*and*] [*Mary*] |
| `empty_filler_head_schema` | (unary) a relative clause without a relative pronoun | the book [*I read*] |
| `empty_spec_head_schema` | (unary) a noun without a determiner | [*books*] |
| `free_relative_schema` | (unary) a free relative clause | [*what you said*] |

The schemas share principles (macros, `@...` in `grammar.tfs`):

- the head feature principle: the mother's HEAD is that of the head
  daughter;
- the valence: the mother's VAL is the head daughter's, without the argument
  that the schema has found (SUBJ, a complement, SPR, a conjunct);
- the nonlocal features: INHER of the mother is the union of those of the
  daughters (at most one daughter has SLASH, REL or F_REL), minus those
  bound (TO_BIND); a filler binds SLASH, and a relative clause REL;
- the semantic principles: the mother's HOOK and XARG are those of the head
  daughter; in `coord_left_schema`, the HOOK is that of the right daughter
  (the conjunction and the right conjunct), so that the coordination's
  relation is the conjunction's.

A sentence is a sign whose VAL is empty and which has no SLASH, REL or F_REL
left (the root condition, `root` in `grammar.tfs`).

## Lexical entries

The grammar has no lexicon of words: the supertagger chooses, for each
word, its candidate lexical entries among the templates of the model.  A
lexical entry is a template followed by the lexical rules applied to it,
and its name says so:

- `[NP.nom<V.bse>NP.acc]`: a template, a word of category `V.bse` (a verb
  in the base form) with a nominative NP on its left (the subject) and an
  accusative NP on its right (the object);
- `[NP.nom<V.bse>NP.acc]-past_verb_rule`: the same, in the past tense;
- `[NP.nom<V.bse>NP.acc]-movement_rule-past_verb_rule`: with its object
  extracted (in a relative clause or a question; the object is then in
  SLASH);
- `[D<N.3sg>]`: a singular noun that takes a determiner; `[<D>]N`: a
  determiner of a noun; `[<NP.3sg.acc>]`: a pronoun.

The lexical rules derive inflected forms (`singular3rd_verb_rule`,
`past_verb_rule`, `plural_noun_rule`, ...) and syntactic variants
(`passive_verb_rule`, `movement_rule`, `imperative_rule`,
`dative_shift_rule`, ...) from the base templates.  They are applied by the
grammar development tools (enju3-devel), not by the parser: the entry of
each word of the treebank is reduced to a base template by inverse lexical
rules, and the templates given to the parser (a model's `templates.tfs`)
are whole entries with their rules applied, named after them (e.g.
`[D<N.3sg>]-plural_noun_rule`).  `types.tfs` only names the rules (types
under `hpsg_lexical_rule`).

## Predicate-argument structures

Each word's lexical entry gives its relation (CONT): its predicate type
(e.g. `verb_arg12`, a verb with two arguments; `noun_arg0`, a noun without
arguments) and its arguments, ARG1 ... ARG5 and MODARG (what a modifier
modifies), which are the HOOK of other signs.  The schemas share these
values while building the phrase, so that at the root every argument is
the relation of another word, or unknown.  The parser's output lists them
as predicate-argument relations between words.  The predicate types and
their arguments are described in
[output-formats.md](output-formats.md#8-predicate-argument-structures), and
their meaning for many constructions in
[output-examples.md](output-examples.md).

## An example

For "I thanked him.", the supertagger gives these entries, and the parser
finds this derivation:

```
            S (subj_head)
           /            \
         NP              VP (head_comp)
         |              /              \
         I          thanked            him
 [<NP.no3sg.nom>]  [NP.nom<V.bse>NP.acc]  [<NP.3sg.acc>]
                   -past_verb_rule
```

The entry of "thanked" has SUBJ `NP.nom` and COMPS `[NP.acc]`.
`head_comp_schema` combines it with "him", the first element of COMPS, and
the VP has COMPS `[]`; `subj_head_schema` combines the VP with "I", its
SUBJ, and the sentence has neither.  The relation of "thanked"
(`verb_arg12`) has as ARG1 the HOOK of its subject's sign and as ARG2 that
of its complement's; at the root, they are the relations of "I" and "him":

```
thanked  thank  VBD  VB  1  verb_arg12  ARG1  I    i    PRP  PRP  0
thanked  thank  VBD  VB  1  verb_arg12  ARG2  him  him  PRP  PRP  2
```

`enju serve` shows the sign of every node of a parse (click a node of the
tree), which is a good way to see how the features are shared.

## Further reading

The design of the grammar and its development from the Penn Treebank are
described in:

- Yusuke Miyao, Takashi Ninomiya, and Jun'ichi Tsujii. 2004.
  Corpus-oriented Grammar Development for Acquiring a Head-driven Phrase
  Structure Grammar from the Penn Treebank. In Proceedings of IJCNLP-04.
- Carl Pollard and Ivan A. Sag. 1994. Head-Driven Phrase Structure Grammar.
  University of Chicago Press.
