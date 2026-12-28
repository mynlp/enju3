# Output formats

This document describes the output of `enju parse` and the meaning of
every element and attribute.  It is adapted from the Enju 2 manual ("How to
use Enju" and "Enju Output Specifications" by Yusuke Miyao, Tsujii
Laboratory, The University of Tokyo), updated for Enju 3.  For the
analyses of particular constructions, see
[output-examples.md](output-examples.md); for the command, see
[usage.md](usage.md).

Contents:

1. [Overview](#1-overview)
2. [Predicate-argument relations (`-d`)](#2-predicate-argument-relations--d)
3. [XML (`-xml`)](#3-xml--xml)
4. [Stand-off (`-so`)](#4-stand-off--so)
5. [JSON (`-json`)](#5-json--json)
6. [Signs (`--format sign`)](#6-signs---format-sign)
7. [Phrase structures: `cons` and `tok`](#7-phrase-structures-cons-and-tok)
8. [Predicate-argument structures](#8-predicate-argument-structures)
9. [HPSG-specific attributes](#9-hpsg-specific-attributes)
10. [The `sentence` element and the parse status](#10-the-sentence-element-and-the-parse-status)
11. [Appendix: Enju categories and Penn Treebank categories](#11-appendix-enju-categories-and-penn-treebank-categories)
12. [Differences from Enju 2](#12-differences-from-enju-2)

## 1. Overview

Enju outputs phrase structures and predicate-argument structures.  Phrase
structures are trees that show how words are combined into phrases and
clauses.  Predicate-argument structures are a set of relations that
describe the semantic relations of the words, phrases and clauses of a
sentence.

For example, the phrase structure of the sentence "John has come." is the
following tree:

```
(S (NP John) (VP has (VP come)))
```

where "S", "NP" and "VP" are the syntactic categories of the phrases.  The
internal nodes are syntactic categories, and the leaves are words.

The predicate-argument structure of the same sentence is given by the
following three relations:

```
< come, arg1, John >
< has, arg1, John >
< has, arg2, come >
```

Each tuple is a labeled relation (a labeled dependency from a word to a
phrase or clause).  The first tuple means that "arg1" (the first argument,
that is, the semantic subject) of "come" is "John".  The first element of a
tuple is a predicate word, the second is the label of the relation, and the
third is an argument phrase or clause of the predicate.  These relations
are those between a predicate and its arguments in predicate logic, so they
do not always follow the syntactic heads and arguments.  For example, when
a prepositional phrase modifies a noun, the preposition is the predicate
and the noun is its "arg1", while in syntax the noun is the head and the
prepositional phrase is not.

There are five output formats, chosen by an option of `enju parse`:

| option | format |
|---|---|
| `-d`, `--format dep` (the default) | predicate-argument relations between words, one per line |
| `-xml`, `--format xml` | XML: the input text with tags for phrases and words, one sentence per line |
| `-so`, `--format so` | stand-off: the tags of the XML with their positions in the input, one tag per line |
| `-json`, `--format json` | the XML as a JSON object, one sentence per line |
| `--format sign` | the JSON with the feature structures (the signs) of the phrases and words |

The predicate-argument relation format has the relations only.  The others
have both the phrase structures and the predicate-argument structures, and
more information on the words and phrases (sections 7 to 10).

## 2. Predicate-argument relations (`-d`)

By default, the output is a set of predicate-argument relations between
words.  For example, the transitive verb "love" takes two nominal
arguments: for the sentence "I love you.", Enju outputs a relation between
"love" and its subject "I" and a relation between "love" and its object
"you".  Each line is one predicate-argument relation, and an empty line
ends each sentence.  The columns of a line are separated by tabs and are
the following:

1. the predicate word as in the input (in the Penn Treebank tokenization)
2. the base form of the predicate word
3. the POS of the predicate word (Penn Treebank POS tags)
4. the POS of the base form of the predicate word (e.g. `VB` for `VBZ`,
   `NN` for `NNS`)
5. the position of the predicate word in the sentence (from 0)
6. the predicate type (see [section 8](#8-predicate-argument-structures))
7. the label of the relation between the predicate and its argument
   (`MOD`, `ARG1`, ..., `ARG4`)
8. the argument word as in the input
9. the base form of the argument word
10. the POS of the argument word
11. the POS of the base form of the argument word
12. the position of the argument word in the sentence

A backslash, tab, line feed or carriage return in a word (or its base form
or POS) is written `\\`, `\t`, `\n` or `\r`, so that each line has its
twelve columns (such a word can be given with the Python API, see
[python-api.md](python-api.md)).

For example, for "Enju is an efficient HPSG parser.":

```
ROOT	ROOT	ROOT	ROOT	-1	ROOT	ROOT	is	be	VBZ	VB	1
is	be	VBZ	VB	1	verb_arg12	ARG1	Enju	enju	NN	NN	0
is	be	VBZ	VB	1	verb_arg12	ARG2	parser	parser	NN	NN	5
an	an	DT	DT	2	det_arg1	ARG1	parser	parser	NN	NN	5
efficient	efficient	JJ	JJ	3	adj_arg1	ARG1	parser	parser	NN	NN	5
HPSG	hpsg	NN	NN	4	noun_arg1	ARG1	parser	parser	NN	NN	5
```

The first line gives the root predicate of the sentence (the semantic head
word of the whole sentence): the predicate is shown as "ROOT" and the label
is also "ROOT".  If an argument of a predicate is missing (for example, the
logical subject of a passive verb without a "by" phrase), it is shown as
"UNKNOWN".  The positions of "ROOT" and "UNKNOWN" are -1.

The position of a word is an integer from zero: in the example, the
position of "Enju" is 0, "is" is 1, ... and "parser" is 5.  The
sentence-final period (or "?" or "!") is not given to the parser, so it has
no position and never appears in the relations.

An argument is shown by its semantic head word: the argument of "is" above
is the phrase "an efficient HPSG parser", shown as "parser".

The label of a relation is one of "MOD", "ARG1", ..., "ARG4".  "ARG1" is
the subject of a verb, the target of modification of a modifier (such as an
adjective, an adverb or a preposition), etc.  "ARG2" is the object of a
verb, a preposition, etc.  The other "ARGx" are the second object or other
complements of verbs, etc.  "MOD" is used for participial constructions and
the like: it is the clause modified by a verbal or adverbial clause, when
the modifying clause has its own ARG1.

A predicate word is not always a head word.  In the example above, the
head word of "an efficient HPSG parser" is "parser", but "parser" is an
argument of the predicate "efficient".  This is because the relation
between "parser" and "efficient" should be the same as in the sentence "An
HPSG parser is efficient".

When the whole sentence cannot be parsed, a fragmental parse is output
(see [section 10](#10-the-sentence-element-and-the-parse-status)): there
is a "ROOT" line for each fragment, and the relations do not always make a
connected graph.

When a sentence is not parsed at all, its output is a line `Parsing
failure: STATUS`, STATUS being the reason (the `parse_status` of
[section 10](#10-the-sentence-element-and-the-parse-status)), and an empty
line.  An empty input line (with `--one-per-line` or `--tokenized`) gives
`Empty line` and an empty line.

The n-best output (`-N`) is not available in this format.

## 3. XML (`-xml`)

In the XML format, the phrase structure and the predicate-argument
structure are shown by XML tags and their attributes, added to the input
text.  Each sentence is output on one line.  The following is the output
for "Enju is an efficient HPSG parser." (the actual output is one line):

```xml
<sentence id="s0" parse_status="success" fom="-4.3689"><cons id="c0" cat="S" xcat="" head="c3"
sem_head="c3" schema="subj_head"><cons id="c1" cat="NP" xcat="" head="c2" sem_head="c2"
schema="empty_spec_head"><cons id="c2" cat="NX" xcat="" head="t0" sem_head="t0"><tok id="t0"
cat="N" pos="NN" base="enju" lexentry="[D&lt;N.3sg&gt;]" pred="noun_arg0">Enju</tok></cons></cons>
<cons id="c3" cat="VP" xcat="" head="c4" sem_head="c4" schema="head_comp"><cons id="c4" cat="VX"
xcat="" head="t1" sem_head="t1"><tok id="t1" cat="V" pos="VBZ" base="be"
lexentry="[NP.nom&lt;V.cpl.bse&gt;NP.acc]-singular3rd_verb_rule" pred="verb_arg12" tense="present"
aspect="none" type="none" voice="active" aux="copular" arg1="c1" arg2="c5">is</tok></cons> <cons
id="c5" cat="NP" xcat="" head="c7" sem_head="c7" schema="spec_head"><cons id="c6" cat="DP" xcat=""
head="t2" sem_head="t2"><tok id="t2" cat="D" pos="DT" base="an" lexentry="[&lt;D&gt;]N"
pred="det_arg1" type="noun_mod" arg1="c7">an</tok></cons> <cons id="c7" cat="NX" xcat="" head="c9"
sem_head="c9" schema="mod_head"><cons id="c8" cat="ADJP" xcat="" head="t3" sem_head="t3"><tok
id="t3" cat="ADJ" pos="JJ" base="efficient" lexentry="[&lt;ADJP&gt;]N" pred="adj_arg1"
type="noun_mod" arg1="c9">efficient</tok></cons> <cons id="c9" cat="NX" xcat="" head="c11"
sem_head="c11" schema="mod_head"><cons id="c10" cat="NP" xcat="" head="t4" sem_head="t4"><tok
id="t4" cat="N" pos="NN" base="hpsg" lexentry="[D&lt;N.3sg&gt;]-noun_adjective_rule"
pred="noun_arg1" type="noun_mod" arg1="c11">HPSG</tok></cons> <cons id="c11" cat="NX" xcat=""
head="t5" sem_head="t5"><tok id="t5" cat="N" pos="NN" base="parser" lexentry="[D&lt;N.3sg&gt;]"
pred="noun_arg0">parser</tok></cons></cons></cons></cons></cons></cons>.</sentence>
```

The whole sentence is enclosed in `<sentence>`.  When the sentence is
parsed, its `parse_status` attribute is "success".  Phrases are enclosed in
`<cons>`, and the attribute `cat` is the phrase symbol of the phrase.  For
example, the noun phrase "an efficient HPSG parser" is `<cons
cat="NP">an efficient HPSG parser</cons>`.

Each word is enclosed in `<tok>`.  The attributes `pos` and `base` are its
part of speech and base form, and `cat` is its category, as for `<cons>`.

Every `cons` and `tok` has an identifier, unique in the output, in the
attribute `id` (`c0`, `c1`, ... for phrases and `t0`, `t1`, ... for
words).  A `cons` has the attribute `head`, the identifier of its syntactic
head daughter, and `sem_head`, that of its semantic head daughter.  For
example, the head of an auxiliary verb phrase is the auxiliary verb, while
its semantic head is the main verb.

The predicate-argument relations of a word are the attributes `mod`,
`arg1`, ..., `arg4` of its `tok`: each is the identifier of an argument
phrase.  In the example above, the `tok` of "is" has `arg1="c1"` and
`arg2="c5"`, the phrases "Enju" and "an efficient HPSG parser".  An unknown
argument has the value `unk`.

The text is copied from the input as it is (with `&`, `<`, `>`, `"` and
`'` escaped), including the spaces between the words and the characters
outside the parse, such as the sentence-final period.  Removing the tags
from a line gives the sentence as in the input (but for the characters
that XML does not allow: control characters are spaces, and U+FFFE and
U+FFFF are U+FFFD, as in the input given to the parser, in which U+200B and
U+FEFF are spaces (U+2002) too; the offsets stay the same).  In the values of the attributes, a tab, a line feed and a
carriage return (possible in a word given through the Python API) are also
written as character references (`&#9;`, `&#10;`, `&#13;`).

When the whole sentence cannot be parsed, a fragmental parse is output: the
`parse_status` is "fragmental parse" and there are several `<cons>`
directly under `<sentence>`, one for each fragment.  When a sentence is not
parsed, its `parse_status` is the reason, and it has no `<cons>` or
`<tok>`.

With `-N n`, each of the n best parses of a sentence is a `<sentence>`
line of its own, best first, with the same `id` (and its own `fom`).

## 4. Stand-off (`-so`)

In the stand-off format, each tag is shown with the positions of its span
in the input.  Each line is one tag.  The XML output above is the following
in the stand-off format:

```
0	33	sentence id="s0" parse_status="success" fom="-4.3689"
0	32	cons id="c0" cat="S" xcat="" head="c3" sem_head="c3" schema="subj_head"
0	4	cons id="c1" cat="NP" xcat="" head="c2" sem_head="c2" schema="empty_spec_head"
0	4	cons id="c2" cat="NX" xcat="" head="t0" sem_head="t0"
0	4	tok id="t0" cat="N" pos="NN" base="enju" lexentry="[D&lt;N.3sg&gt;]" pred="noun_arg0"
5	32	cons id="c3" cat="VP" xcat="" head="c4" sem_head="c4" schema="head_comp"
5	7	cons id="c4" cat="VX" xcat="" head="t1" sem_head="t1"
5	7	tok id="t1" cat="V" pos="VBZ" base="be" lexentry="[NP.nom&lt;V.cpl.bse&gt;NP.acc]-singular3rd_verb_rule" pred="verb_arg12" tense="present" aspect="none" type="none" voice="active" aux="copular" arg1="c1" arg2="c5"
8	32	cons id="c5" cat="NP" xcat="" head="c7" sem_head="c7" schema="spec_head"
8	10	cons id="c6" cat="DP" xcat="" head="t2" sem_head="t2"
8	10	tok id="t2" cat="D" pos="DT" base="an" lexentry="[&lt;D&gt;]N" pred="det_arg1" type="noun_mod" arg1="c7"
11	32	cons id="c7" cat="NX" xcat="" head="c9" sem_head="c9" schema="mod_head"
11	20	cons id="c8" cat="ADJP" xcat="" head="t3" sem_head="t3"
11	20	tok id="t3" cat="ADJ" pos="JJ" base="efficient" lexentry="[&lt;ADJP&gt;]N" pred="adj_arg1" type="noun_mod" arg1="c9"
21	32	cons id="c9" cat="NX" xcat="" head="c11" sem_head="c11" schema="mod_head"
21	25	cons id="c10" cat="NP" xcat="" head="t4" sem_head="t4"
21	25	tok id="t4" cat="N" pos="NN" base="hpsg" lexentry="[D&lt;N.3sg&gt;]-noun_adjective_rule" pred="noun_arg1" type="noun_mod" arg1="c11"
26	32	cons id="c11" cat="NX" xcat="" head="t5" sem_head="t5"
26	32	tok id="t5" cat="N" pos="NN" base="parser" lexentry="[D&lt;N.3sg&gt;]" pred="noun_arg0"
```

The columns of a line are separated by tabs.  The first and the second
columns are the start and the end positions of the span.  Positions are
byte offsets (in UTF-8) from the beginning of the input, not of the
sentence.  The span of `sentence` is that of the sentence in the input
(here including the final period).  The last column is the content of the
tag: the name of the tag (`sentence`, `cons` or `tok`) and its attributes,
which are the same as in the XML format.  An empty line ends each sentence.

## 5. JSON (`-json`)

The JSON format has the same information as the XML format.  Each sentence
is one line, a JSON object:

```
{"sentence": {ATTRIBUTES}, "text": TEXT, "trees": [ELEMENT, ...]}
```

- `sentence`: the attributes of the `<sentence>` element of the XML
  (`id`, `parse_status`, `fom`), as an object of strings.
- `text`: the text of the sentence as in the input.
- `trees`: the trees: one for a parsed sentence, one for each fragment of
  a fragmental parse, none for a sentence that is not parsed.

An element is a phrase (`cons`) or a word (`tok`):

```
{"tag": "cons", "attrs": {ATTRIBUTES}, "start": S, "end": E, "children": [ELEMENT, ...]}
{"tag": "tok", "attrs": {ATTRIBUTES}, "start": S, "end": E, "text": WORD}
```

`attrs` are the attributes of the element, the same as in the XML and in
the same order (the values are strings, not escaped as in the XML).  `start`
and `end` are the span of the element in `text`, in characters (Unicode
code points), from the beginning of the sentence: `text[start:end]` in
Python is the text of the element.  Note that this is not the same as in
the stand-off format, whose positions are bytes from the beginning of the
input.

For example, "John runs." (the actual output is one line):

```json
{"sentence":{"id":"s0","parse_status":"success","fom":"-1.64718"},"text":"John runs.",
 "trees":[{"tag":"cons","attrs":{"id":"c0","cat":"S","xcat":"","head":"c3","sem_head":"c3",
 "schema":"subj_head"},"start":0,"end":9,"children":[{"tag":"cons","attrs":{"id":"c1","cat":"NP",
 "xcat":"","head":"c2","sem_head":"c2","schema":"empty_spec_head"},"start":0,"end":4,"children":[
 {"tag":"cons","attrs":{"id":"c2","cat":"NX","xcat":"","head":"t0","sem_head":"t0"},"start":0,
 "end":4,"children":[{"tag":"tok","attrs":{"id":"t0","cat":"N","pos":"NNP","base":"john",
 "lexentry":"[D<N.3sg>]","pred":"noun_arg0"},"start":0,"end":4,"text":"John"}]}]},{"tag":"cons",
 "attrs":{"id":"c3","cat":"VP","xcat":"","head":"t1","sem_head":"t1"},"start":5,"end":9,
 "children":[{"tag":"tok","attrs":{"id":"t1","cat":"V","pos":"VBZ","base":"run",
 "lexentry":"[NP.nom<VP.bse>]-singular3rd_verb_rule","pred":"verb_arg1","tense":"present",
 "aspect":"none","type":"none","voice":"active","aux":"minus","arg1":"c1"},"start":5,"end":9,
 "text":"runs"}]}]}]}
```

An empty input line (with `--one-per-line`) gives

```json
{"sentence":{"id":"s1","parse_status":"empty line"},"text":"","trees":[]}
```

With `-N n`, each of the n best parses is a line of its own with the same
sentence `id`, as in the XML.

## 6. Signs (`--format sign`)

`--format sign` writes the JSON format with the feature structures (the
HPSG signs) of the phrases and words.  The signs share their parts (the
sign of a phrase has the signs of its daughters in it, and structure
sharing in HPSG makes nodes shared), so they are written as one graph of
nodes:

- the sentence object has `"nodes": [NODE, ...]`, the nodes of the graph,
  each referred to by its index in this array;
- each `cons` element has `"sign": N`, the node of its sign (a word's sign
  is that of the `cons` right above its `tok`).

A node is one of

```
{"type": "t"}                               a type (with no features shown)
{"type": "t", "feats": [["F", 1], ...]}     a type and its features (feature name, node)
{"list": [1, 2], "tail": 3}                 a list (no "tail" if it ends with an empty list that is not shared)
{"list": []}                                the empty list
{"type": "list", "elem": "t"}               a list of unknown length (of elements of type t; no "elem" for any type)
{"string": "s"}, {"int": 1}, {"float": 1.5}
```

Features whose value is the most general one and is not shared are left
out.  The types and features are those of the grammar (see
[grammar-format.md](grammar-format.md) and `grammars/english/types.tfs`).
This output is much larger than the others; it is meant for programs that
show or inspect the analyses, such as the web page of `enju serve`, which
shows the signs as attribute-value matrices.

## 7. Phrase structures: `cons` and `tok`

Phrase structures are represented by two tags, `cons` and `tok`: `cons` is
an internal node, and `tok` is a leaf of the tree.  In general, `cons`
corresponds to phrases and clauses (constituents), and `tok` to words and
punctuation (tokens).  Every `cons` and `tok` has a unique identifier,
which is used to show the targets of the predicate-argument relations.

Attributes of `cons`:

| attribute | |
|---|---|
| `id` | identifier |
| `cat` | syntactic category |
| `xcat` | extra features of the syntactic category |
| `head` | identifier of the syntactic head daughter |
| `sem_head` | identifier of the semantic head daughter |
| `schema` | the schema (grammar rule) applied (see [section 9](#9-hpsg-specific-attributes)) |

Attributes of `tok` (in this order):

| attribute | |
|---|---|
| `id` | identifier |
| `cat` | syntactic category |
| `pos` | Penn Treebank part-of-speech tag |
| `base` | base form |
| `lexentry` | the lexical entry ([section 9](#9-hpsg-specific-attributes)) |
| `pred` | the predicate type ([section 8](#8-predicate-argument-structures)) |
| `tense`, `aspect`, `type`, `voice`, `aux` | verbs ([section 9](#9-hpsg-specific-attributes)) |
| `type` | the syntactic type of other words ([section 9](#9-hpsg-specific-attributes)) |
| `mod`, `arg1`, ..., `arg4` | the arguments ([section 8](#8-predicate-argument-structures)) |

A tree of constituents is shown by nested `cons` tags.  In the output of
Enju, all trees have only binary or unary branches: each `cons` has one
or two `cons` in it.  Each `tok` is in a `cons` of its own (a preterminal,
which has no `schema`).

The syntactic category of a constituent is the attribute `cat`.  Its value
is a part of speech (e.g. `ADJ`) followed by a suffix that shows whether
the constituent is a saturated phrase (`P`) or not (`X`, a constituent
that still needs a complement, a specifier or a subject).  The parts of
speech are:

| | |
|---|---|
| `ADJ` | adjective |
| `ADV` | adverb |
| `CONJ` | coordinating conjunction |
| `C` | complementizer |
| `D` | determiner |
| `N` | noun |
| `P` | preposition |
| `SC` | subordinating conjunction |
| `V` | verb |

Other symbols are other kinds of constituents.  They are used as values of
`cat` without suffixes:

| | |
|---|---|
| `COOD` | part of a coordination (a conjunction with its right conjunct) |
| `PN` | punctuation |
| `PRT` | particle |
| `S` | sentence (a finite clause with its subject) |

The category of a word is the `cat` of its `tok`.  The values are the
same as above, without the suffixes.  The attributes `pos` and `base` are
the morphological information: the Penn Treebank POS tag and the base form
of the word.

For example, the `cat` of the `tok` of the word "John" is `N`, because it
is a noun.  Its `pos` is `NNP`, a singular proper noun.  It makes a nominal
constituent without a determiner, so it is in a `cons` with `cat="NX"`.
Since this constituent becomes a noun phrase with an empty determiner, it
is in another `cons` with `cat="NP"`.

As the symbols of `cat` are coarse, `xcat` shows some important
distinctions.  Its value is a space-separated set of the following values
(often empty):

| | |
|---|---|
| `COOD` | a coordinated phrase or clause |
| `IMP` | an imperative sentence |
| `INV` | subject-verb inversion |
| `Q` | an interrogative sentence with subject-verb inversion |
| `REL` | a relativizer is included |
| `FREL` | a free relative is included |
| `TRACE` | a trace (an extracted argument) is included |
| `WH` | a wh-question word is included |

The values of `head` and `sem_head` are identifiers of daughters of the
constituent (for a preterminal `cons`, the identifier of its `tok`).

The syntactic head of a constituent, `head`, is the daughter that
determines the syntactic properties of the constituent.  Usually, the head
of an X phrase (X = verb, noun, adjective, etc.) is X.  The head of a
sentence is its verb phrase.

The semantic head of a constituent, `sem_head`, is the daughter that
mainly conveys its meaning.  Function words are not semantic heads even
when they are syntactic heads, while content words are both.  `head` and
`sem_head` differ in the following cases:

- auxiliary verbs: `head` is the auxiliary verb, while `sem_head` is the
  main verb;
- complementizer phrases (that, whether, for, and the to of the
  to-infinitive): `head` is the complementizer, while `sem_head` is the
  clause (or the verb phrase);
- quotation: `head` is the quotation mark, while `sem_head` is the
  content of the quotation;
- the passive "by" phrase: `head` is "by", while `sem_head` is the object
  of "by";
- the dative "to" phrase: `head` is "to", while `sem_head` is the object of
  "to";
- coordination: `head` is the left conjunct, while `sem_head` is the
  coordinating conjunction with the right conjunct (`COOD`), whose
  semantic head is the conjunction.

In other cases, `head` is the same as `sem_head`.

## 8. Predicate-argument structures

Predicate-argument structures are the attributes `pred`, `mod`, `arg1`,
..., `arg4` of `tok`.  `pred` is the type of the predicate.  The others are
identifiers of constituents.  For example, when `pred` is `verb_arg1` and
`arg1` is `c1`, the first argument (the semantic subject) of the word is
the phrase or clause with the identifier `c1`.  An argument is a phrase
headed by the argument word: the phrase that the predicate's phrase
combines with, when the argument word heads it (e.g. the phrase that a
modifier modifies, which may be smaller than the whole noun phrase), and
otherwise the highest `cons` that the argument word heads; or `unk`
when the argument is unknown (e.g. the subject of an imperative, or the
logical subject of a passive without "by").

The value of `pred` is the name of a part of speech (`noun`, `verb`, ...)
followed by the arguments that the word takes:

| `pred` | words |
|---|---|
| `noun_arg0`, `noun_arg1`, `noun_arg2`, `noun_arg12` | nouns: no argument; modifying a noun or a verb phrase (arg1); with a complement (arg2) |
| `it_arg1` | expletive "it" (arg1: the extraposed clause) |
| `there_arg0` | expletive "there" |
| `verb_arg1`, `verb_arg12`, `verb_arg123`, `verb_arg1234` | verbs (and the copula), with their arguments |
| `verb_mod_arg1`, `verb_mod_arg12`, `verb_mod_arg123`, `verb_mod_arg1234` | verbs that modify something (participles etc.): `mod` is what they modify |
| `aux_arg12`, `aux_mod_arg12` | auxiliary verbs (arg1: the subject, arg2: the verb phrase) |
| `adj_arg1`, `adj_arg12`, `adj_mod_arg1`, `adj_mod_arg12` | adjectives and adverbs (and particles) |
| `prep_arg12`, `prep_arg123`, `prep_mod_arg12`, `prep_mod_arg123` | prepositions (arg1: what they modify or are predicated of, arg2: the object) |
| `lgs_arg2` | "by" of the logical subject of a passive (arg2: the object of "by") |
| `dtv_arg2` | "to" of a dative (arg2: the object of "to") |
| `det_arg1` | determiners (arg1: the noun) |
| `poss_arg12`, `poss_arg2` | possessive "'s" (arg1: the possessed, arg2: the possessor) |
| `comp_arg1`, `comp_arg12`, `comp_mod_arg1`, `comp_mod_arg12` | complementizers (that, whether, for, the infinitival "to") |
| `relative_arg1`, `relative_arg12` | relative pronouns (arg1: the noun modified by the relative clause) |
| `conj_arg1`, `conj_arg12`, `conj_arg123` | subordinating conjunctions (arg1: the main clause, arg2: the subordinate clause) |
| `coord_arg12` | coordinating conjunctions (arg1: the left conjunct, arg2: the right conjunct) |
| `gap_mod_arg1`, `gap_mod_arg12`, `gap_mod_arg123`, `gap_mod_arg1234` | the conjunction of a gapped conjunct ("John likes apples, and Mary oranges"): `mod` is the first conjunct, `arg1`, ... the remnants of the gapped conjunct. Also the conjunction of an asymmetric coordination, where a phrase is extracted from the first conjunct only ("'Yes,' he said, and left"): `mod` is the first conjunct, `arg2` (or `arg1` for a clause) the second |
| `punct_arg1` | punctuation (arg1: the phrase it attaches to) |
| `app_arg12` | the comma of an apposition (arg1, arg2: the two noun phrases) |
| `lparen_arg123`, `rparen_arg0` | parentheses (arg1: what the parenthetical attaches to, arg2: its content, arg3: the closing parenthesis) |
| `quote_arg2`, `quote_arg12`, `quote_arg23`, `quote_arg123` | quotation marks |

The numbers of the arguments ("X" of "argX") follow the order of the
words in a declarative sentence.  For nouns, verbs, adjectives, adverbs and
prepositions, `arg1` is the argument on the left, and `arg2`, ..., `arg4`
are the arguments on the right, from left to right.  `mod` is what a verb
phrase modifier modifies (e.g. the main clause of a participial
construction).  For complementizers and determiners, the phrase or clause
that depends on them is `arg1`.  The complement of "'s" (e.g. "John" in
"John's") is `arg2`.  For punctuation and particles, the phrase that they
depend on is `arg1`.  For subordinating and coordinating conjunctions, the
main or left conjunct is `arg1`, and the other is `arg2`.

For example, "A beautiful butterfly is coming into my room." has the
following predicate-argument relations:

```
< A, arg1, beautiful butterfly >
< beautiful, arg1, butterfly >
< is, arg1, A beautiful butterfly >
< is, arg2, coming into my room >
< coming, arg1, A beautiful butterfly >
< into, arg1, coming >
< into, arg2, my room >
< my, arg1, room >
```

In the XML format, each relation is an attribute of `tok`.  For example,
the identifier of the phrase "A beautiful butterfly" being `c1`, the `tok`
of "coming" is (with the attributes not related omitted)

```xml
<tok id="t4" cat="V" pos="VBG" base="come" pred="verb_arg1" arg1="c1">coming</tok>
```

## 9. HPSG-specific attributes

The grammar of Enju has rich linguistic information, and some of it is
output as attributes of `cons` and `tok`.

Attributes of `cons`:

| attribute | values | |
|---|---|---|
| `schema` | `subj_head`, `head_comp`, `spec_head`, `head_mod`, `mod_head`, `filler_head`, `head_relative`, `coord_left`, `coord_right`, `empty_filler_head`, `empty_spec_head`, `free_relative` | the schema applied |

The schemas are the grammar rules of Enju (see `grammars/english/grammar.tfs`):

| schema | |
|---|---|
| `subj_head` | a subject and a verb phrase |
| `head_comp` | a head and its complement |
| `spec_head` | a specifier (e.g. a determiner) and a head |
| `head_mod` | a head and a modifier on its right |
| `mod_head` | a modifier and a head on its right |
| `filler_head` | a filler (an extracted phrase: a wh-phrase, a relative pronoun, a topic) and a clause with its trace |
| `head_relative` | a noun and a relative clause |
| `coord_left` | a left conjunct and the conjunction with the right conjunct |
| `coord_right` | a coordinating conjunction and its right conjunct |
| `empty_filler_head` (unary) | a relative clause without a relative pronoun ("the man Mary loves") |
| `empty_spec_head` (unary) | a noun phrase with an empty determiner ("John", "birds") |
| `free_relative` (unary) | a noun phrase made of a free relative clause ("what I eat") |

Attributes of `tok`:

| attribute | values | |
|---|---|---|
| `tense` | `untensed`, `past`, `present` | the tense of a verb |
| `aspect` | `none`, `perfect`, `progressive`, `perfect-progressive` | the aspect of a verb |
| `voice` | `active`, `passive` | the voice of a verb |
| `aux` | `minus`, `modal`, `have`, `be`, `do`, `copular`, `plus` | auxiliary verb or not |
| `type` | `none` (verbs only), `pred`, `noun_mod`, `verb_mod`, `adj_mod`, `prep_mod`, `other_mod`, `pred_mod` | the syntactic type |
| `lexentry` | (see below) | the lexical entry |

All `cons` except the preterminals (those right above a `tok`) have a
`schema`.  All verbs have `aux`; it is `minus` for main verbs, `copular`
for the copula "be", `modal`, `have`, `be` and `do` for those auxiliary
verbs, and `plus` for other auxiliaries.  Main verbs (aux="minus" or
aux="copular") also have `tense`, `aspect`, `type` and `voice`.  The tense
and aspect of a verb phrase are given to its main verb: in "John has been
sleeping", "sleeping" has `tense="present"` and
`aspect="perfect-progressive"`, while "has" and "been" have only `aux`.

The `type` attribute is the syntactic type of a word: `pred` means
predicative; `noun_mod`, `verb_mod`, `adj_mod`, `prep_mod` and `other_mod`
mean a modifier of nouns, verbs, adjectives, prepositions and other words;
and `pred_mod` means a predicative modifier.  A verb has `type="none"` when
it is not one of these; another word has no `type` then (it is an argument,
or the head of the sentence).

Every `tok` has `lexentry`, the name of its lexical entry: the name of the
lexical template followed by the lexical rules applied to it, joined by
hyphens.  For example, `[NP.nom<V.bse>NP.acc]-singular3rd_verb_rule` is the
entry made from the template `[NP.nom<V.bse>NP.acc]` (a transitive verb in
the base form: a nominative NP on the left and an accusative NP on the
right of `V.bse`) by the rule `singular3rd_verb_rule` (the third person
singular present form).  The templates come with each model (in
`MODEL/grammar/templates.tfs`).

## 10. The `sentence` element and the parse status

A string processed by Enju as a sentence is enclosed in `sentence` and has
an identifier (`id`: `s0`, `s1`, ...).  The attribute `parse_status` shows
whether parsing has succeeded.  It is "success" when parsing succeeded;
otherwise it is one of the following:

| `parse_status` | |
|---|---|
| `fragmental parse` | the parser could not make an analysis that covers the whole sentence, and outputs a sequence of fragments instead |
| `empty line` | the input line is empty |
| `no successful parse` | the parser could not make an analysis |
| `lexical entry assignment error` | the lexical entries of a word could not be assigned |
| `sentence length limit exceeded` | the number of words is larger than the limit (`-W`) |
| `text too long for the encoder` | the sentence is too long for the input of the neural encoder (512 subwords), though its number of words is within the limit (e.g. a sentence with a very long word) |
| `edge number limit exceeded` | the number of edges is larger than the limit (`-E`) |
| `memory limit exceeded` | the parser ran out of the memory allowed (`--max-memory`) |
| `time limit exceeded` | the parsing time exceeded the limit (`--max-time`) |
| `semantics error` | the predicate-argument structure could not be built for the analyses tried |
| `XML encoding error` | the analysis could not be output (please report it if you find this) |

By default, a sentence without an analysis that covers it gets a
fragmental parse: the sequence of partial analyses (edges of the chart)
that covers the sentence with the best score, each fragment costing a
penalty (`--fragment-penalty`).  With `--no-fragments`, such a sentence
gets one of the failures above instead.

The attribute `fom` (figure of merit) is the score of the parse given by
the disambiguation model: the sum of the scores of the lexical entries and
of the rule applications of the parse (for a fragmental parse, minus the
penalties).  Higher is better.  It is not a probability, and scores of
different sentences are not comparable.  A sentence without a parse has
no `fom` (one whose output could not be made, `XML encoding error`, has
the `fom` of its parse).

## 11. Appendix: Enju categories and Penn Treebank categories

The following is a rough sketch of the correspondence between the
syntactic categories of Enju and those of the Penn Treebank (PTB).  It does
not mean that the output of Enju can be formally translated into PTB-style
trees.  The output of Enju is based on HPSG, which is different from the
annotation policy of the PTB, so the trees and categories are often
different from those of the PTB.  Still, it gives an idea of what Enju
outputs.

| Enju `cat` | Enju `xcat` | PTB |
|---|---|---|
| ADJP | | ADJP, QP (number expression) |
| ADJP | REL | WHADJP (relativizer) |
| ADJP | FREL | WHADJP (free relative) |
| ADJP | WH | WHADJP (wh-phrase) |
| ADVP | | ADVP |
| ADVP | REL | WHADVP (relativizer) |
| ADVP | FREL | WHADVP (free relative) |
| ADVP | WH | WHADVP (wh-phrase) |
| CONJP | | CONJP |
| CP | | SBAR (complementizer phrase) |
| DP | | NP (possessive), QP (quantifier) |
| NP | | NP |
| NX | | NX, NAC |
| NP | REL | WHNP (relativizer) |
| NP | FREL | WHNP (free relative) |
| NP | WH | WHNP (wh-phrase) |
| PP | | PP |
| PP | REL | WHPP (relativizer) |
| PP | WH | WHPP (wh-phrase) |
| PRT | | PRT |
| S | | S |
| S | INV | SINV |
| S | Q | SQ |
| S | REL | SBAR (relative clause) |
| S | FREL | SBAR (free relative clause) |
| S | WH | SBARQ |
| SCP | | SBAR (subordinate clause) |
| VP | | VP, RRC |
| | | PRN, INTJ, LST, X |

## 12. Differences from Enju 2

The formats are those of Enju 2 (2.4).  The differences are:

- New formats: JSON (`-json`) and the signs (`--format sign`).  The CoNLL
  format (`-conll`) and the CGI server (`-cgi`) of Enju 2 are not
  available; `enju serve` gives a web page instead (see
  [usage.md](usage.md)).
- `fom` is the score of Enju 3's disambiguation model (a neural model),
  not that of Enju 2's model; the values are different.
- The names of lexical entries (`lexentry`) have no `_lxm` suffix (Enju 2:
  `[D<N.3sg>]_lxm`; Enju 3: `[D<N.3sg>]`).
- The predicate types `gap_mod_arg1`, ..., `gap_mod_arg1234` (gapping and
  asymmetric coordination) and `comp_mod_arg12` are new.
- The parse statuses `memory limit exceeded`, `time limit exceeded`,
  `semantics error` and `text too long for the encoder` are new;
  Enju 2's `POS tagging error`, `parser setup error`, `unknown error` and
  `fatal error` do not occur.
- The sentence-final period (or "?" or "!") is not given to the parser:
  it has no `tok` and no position in the `-d` output.
- The input is plain text (or tokenized text with `-nt`); text tagged with
  POS tags is not taken (Enju 3 tags the words itself).
