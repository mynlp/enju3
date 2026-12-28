# Grammar files

A grammar is a set of text files and a configuration, `grammar.toml`, that
names them.  The parser knows nothing about the grammar's types and features
beyond what the configuration says: the declarations it reads are
`binary_rule`, `unary_rule` and `root`, and the paths it needs (for
semantics and output) are given in `grammar.toml`.

| file | contents |
|---|---|
| `types.tfs` | type definitions |
| `templates.tfs` | lexical templates (extracted from a treebank) |
| `grammar.tfs` | rules, macros and the root condition |
| `grammar.toml` | configuration of the parser |

`grammars/english/` is the Enju English grammar in this format, without its
lexical templates: they are extracted from a treebank by `enju3-devel`, and
each model has the grammar with them (`MODEL/grammar`, written by
`enju-devel grammar` and `enju train-forest --grammar`).

## Two stages

1. **Parsing**: CKY over signs from which the features listed in
   `[parse] restrict` (for Enju CONT, PHON, DTRS and LEX_SPEC) are removed.
   Goals of rules that concern only the removed features (e.g. the `append`
   of PHON) are not evaluated.
2. **Semantics**: along the chosen derivation, the rules are applied again to
   the full signs, with the words' information added to their lexical
   entries (`[semantics] lexical`).  The output (`crates/enju-output`) then
   reads the predicate-argument structures off the words' relations.

A derivation can thus succeed in parsing and fail in semantics; the parser
then takes the next best derivation.

## Types (`types.tfs`)

```
decl     ::= name "<-" "[" name { "," name } "]" [ "+" "[" feature { "," feature } "]" ] "."
feature  ::= FEAT "\" value
value    ::= name | "list" "(" name ")"
```

```prolog
word <- [bot] + [SURFACE\string, POSITION\integer].
hpsg_valence <- [bot] + [SUBJ\synsem_opt, COMPS\list(hpsg_synsem_base), SPR\spr].
```

A type lists its supertypes (multiple inheritance is allowed; every pair of
types must have a unique greatest lower bound) and the features it
introduces, with the type of their values.  `bot` is the top of the
hierarchy; `string`, `integer`, `float` and `list` are built in, and
`list(t)` is a list of elements of type `t`.  Comments start with `%`.

## Feature structure descriptions

Templates, rules and the configuration describe feature structures in this
notation:

```
disj  ::= conj { ";" conj }      (where the context allows disjunction)
conj  ::= term { "&" term }
term  ::= FEAT "\" term          feature value
        | type | "list" "(" type ")"
        | "$" NAME | "_"          variable (structure sharing) / anonymous
        | STRING | INT | FLOAT
        | "@" NAME                macro reference
        | "(" disj ")"
        | "[" "]" | "[" disj { "," disj } [ "|" disj ] "]"
```

e.g. `SYNSEM\LOCAL\CAT\(HEAD\hpsg_noun & VAL\COMPS\[])`.  A description is
built by unification, so appropriateness is enforced and an inconsistent
description is an error.  A path is written `SYNSEM\LOCAL\CAT\VAL\COMPS[0]`
(`[i]` for the i-th element of a list).

## Lexical templates (`templates.tfs`)

A template is a named description: `"[D<N.3sg>]" := hpsg_word & SYNSEM\(...).`
The grammar has no lexicon: the lexical entries of each word (template
names) are given to the parser, by the supertagger.  Other templates
than those of `grammar.toml` can be given when loading a grammar
(`Package::load_with_templates`, `enju_parser.Grammar(path, templates=...)`).

## Rules (`grammar.tfs`)

```prolog
% A macro is copied at each reference; its variables are its own.
@head_feature_principle := [SYNSEM\LOCAL\CAT\HEAD\$H, SYNSEM\LOCAL\CAT\HEAD\$H].
@union := [none, none, none] ; [none, $S & some, $S] ; [$S & some, none, $S].

binary_rule(subj_head_schema, $Left, $Right, $Mother) :=
    $Left = SYNSEM\(...),
    $Right = SYNSEM\(...),
    $Mother = SYNSEM\(...) & DTRS\(HEAD_DTR\$Right & NONHEAD_DTR\$Left),
    [$Right, $Mother] = @head_feature_principle,
    [$LSlash, $RSlash, $Slash] = @union,
    append($LPhon, $RPhon, $Phon).

unary_rule(empty_spec_head_schema, $Dtr, $Mother) := ...

root($Sign) := $Sign = SYNSEM\(...).
```

- The first argument of a rule is its name, a label in derivations and for
  the disambiguation model; which daughter is the head and the like are in
  the feature structures.
- The body is a sequence of goals: equations `term = term`, where terms may
  have macros and disjunctions, and `append(A, B, C)` of lists.
- Equations without disjunction are compiled into the rule's feature
  structure; disjunctions and `append` are evaluated after the daughters are
  unified, every alternative that succeeds giving a mother.
- Unary rules are applied to the signs of a span, and to their results,
  until no new sign appears: a unary rule should not apply to its own
  results without end (parsing then stops at a limit of the parser), and
  the unary rules should not give a sign back from itself (a cycle: some of
  the derivations through it are then left out of the forest).

## Configuration (`grammar.toml`)

Paths of files are relative to `grammar.toml`.

```toml
types = "types.tfs"
templates = "templates.tfs"                        # optional: none without it
rules = "grammar.tfs"

[parse]
restrict = ["CONT", "PHON", "DTRS", "LEX_SPEC"]   # features removed while parsing
quick_check = ['SYNSEM\LOCAL\CAT\HEAD', ...]        # paths of the quick check

[semantics]
lexical = '''PHON\[{surface}] & LEX_SPEC\(...)'''  # added to a lexical entry ({surface},
                                                   # {template}, {position}, and any other
                                                   # property of the words: {NAME})
daughters = ['DTRS\HEAD_DTR', 'DTRS\NONHEAD_DTR']  # where the daughters are in a mother

[output]
...

[output.pas]
lex_spec = 'LEX_SPEC'
relations = ['SYNSEM\LOCAL\CONT\HOOK', 'SYNSEM\LOCAL\CONT\RELS']
predicate = 'PRED'
arguments = [['MODARG', 'mod'], ['ARG1', 'arg1'], ...]
argument_position = 'PRED\LEX_WORD\POSITION'
head = 'SYNSEM\LOCAL\CONT\HOOK'
unknown = 'unknown_relation'
relation_suffix = '_relation'
```

`[parse]` and `[semantics]` are the parser's (`crates/hpsg-parser`), which
assumes nothing else about the grammar; `[output]` is that of the Enju
grammar (`crates/enju-output`), which other grammars do without
(`enju.core`): it is read by `enju_parser.enju.EnjuGrammar`, and
`enju_parser.Grammar` ignores it.

- `[semantics]`: `lexical` is added to each word's lexical entry, with
  `{surface}`, `{template}` (its template's name), `{position}` (the word's
  index, an integer) and `{NAME}` for any other property NAME given with
  the words (strings) replaced (see `enju.core` in
  [python-api.md](python-api.md); the Enju grammar names none: the base
  forms and POS tags of its words are for its output only).  A
  word without a property that `lexical` names is an error.  Each daughter
  of each rule must be in the mother at one of the paths `daughters` (with
  the full signs); the words' signs, and the signs of the nodes of a
  derivation, are found in the root's sign by them.
- `[output.pas]`: a word's own relation is the one among its `relations`
  whose `predicate` is identical to its `lex_spec`; its `arguments` are the
  words at `argument_position` of their values (unknown for the `unknown`
  type or a non-maximal one).  `head` is the semantic head relation of a
  sentence.
- `[output]`: the labels of the XML, stand-off and JSON output (categories, schema
  names, tense, aspect, voice and other attributes of words) by conditions
  on the signs: unifiability with descriptions, types at paths, and the
  types of the words' relations.  See the comments in
  `grammars/english/grammar.toml`.

## The Enju English grammar

`grammars/english/` has the types, the ID schemas and principles and the
root condition of the English HPSG grammar.  Its representation:

- Lists are native lists.  Values that have at most one element
  (SUBJ, SPEC, MOD, SLASH, REL, F_REL) are optional values: `none`, or
  `some & ELEM\X`.  QUE is a list (it can collect several wh-relations).
- SPR has its own types, which also say whether the specifier has been
  expressed:
  `spr_saturated`, `spr_unsaturated & SPR_SYNSEM\X`, `spr_exp`, `spr_unexp`,
  `spr_unexp_saturated`, `spr_unexp_unsaturated`.
- There are no features or principles used only by the probabilistic model
  (adjacency, commas); the semantic principles share HOOK, XARG and
  LEX_SPEC, and relations are read from the words.
