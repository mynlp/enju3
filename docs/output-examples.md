# Output for constructions

This document is a guide to reading the output of Enju for various
linguistic constructions.  It is adapted from "Enju XML Format", the
example-based guide of the Enju 2 manual (Tsujii Laboratory, The University
of Tokyo), and all the outputs in it are those of Enju 3.

Contents:

1. [Introduction](#1-introduction)
2. [Nouns](#2-nouns)
3. [Determiners](#3-determiners)
4. [Verbs](#4-verbs)
5. [Auxiliaries](#5-auxiliaries)
6. [Prepositions and particles](#6-prepositions-and-particles)
7. [Adjectives](#7-adjectives)
8. [Adverbs](#8-adverbs)
9. [Copulas](#9-copulas)
10. [Relative clauses](#10-relative-clauses)
11. [Connectives](#11-connectives)
12. [Interrogatives](#12-interrogatives)
13. [Other constructions](#13-other-constructions)
14. [Punctuation](#14-punctuation)
15. [Time expressions and numbers](#15-time-expressions-and-numbers)
16. [Converting the XML output into the bracketed notation](#16-converting-the-xml-output-into-the-bracketed-notation)

## 1. Introduction

Enju is based on the theory of HPSG (Head-driven Phrase Structure
Grammar), and it computes analyses of sentences made of feature
structures.  Reading these structures directly needs a good knowledge of
HPSG.  So Enju outputs a summary of its analysis in XML (or the same in
other formats), which is meant for further processing in NLP applications
without any knowledge of HPSG.

This document explains the output by examples: for each construction, it
shows the output for an example sentence, and how each syntactic and
semantic relation is shown in it.

Enju outputs both phrase structures and predicate-argument structures.
Phrase structures look like the parse trees of CFG parsers, while
predicate-argument structures do not always make trees.  In the XML
format, phrase structures are shown by the nesting of XML tags, and
predicate-argument structures by attributes that point to the identifiers
of the tags.  There are other attributes for more information, such as
tense and aspect.  For all the tags and attributes, see
[output-formats.md](output-formats.md).

The XML format is hard for people to read, so in this document the output
is shown in a bracketed notation, like that of the Penn Treebank, with only
the attributes needed for the explanation.  [Section
16](#16-converting-the-xml-output-into-the-bracketed-notation) shows how to
convert the XML output into this notation.

The following is the XML output for "He walks." (with some attributes
left out, and indented):

```xml
<sentence id="s0" parse_status="success">
  <cons id="c0" cat="S" head="c2" sem_head="c2" schema="subj_head">
    <cons id="c1" cat="NP" head="t0" sem_head="t0">
      <tok id="t0" cat="N" pos="PRP" base="he" pred="noun_arg0">He</tok>
    </cons>
    <cons id="c2" cat="VP" head="t1" sem_head="t1">
      <tok id="t1" cat="V" pos="VBZ" base="walk" pred="verb_arg1" arg1="c1">walks</tok>
    </cons>
  </cons>.
</sentence>
```

In the bracketed notation, it is

```
(S
    (NP[id=c1] He[pred=noun_arg0] )
    (VP walks[pred=verb_arg1, arg1=c1] ) )
```

A phrase (`cons`) is `(CAT ...)`, where CAT is its `cat`, followed by the
values of its `xcat` joined by hyphens if any (`S-COOD`, `NP-REL`).  A word
(`tok`) is shown with its preterminal `cons`: `(VP walks)` is a `cons`
with `cat="VP"` that has the `tok` of "walks" in it.  In brackets after a
phrase or a word:

- `id`: the identifier, shown only if something refers to it;
- `head` and `sem_head`: shown only if they are different;
- `pred` and the arguments (`mod`, `arg1`, ...): shown for the words that
  have arguments; in some examples also `pred` of other words (e.g.
  `noun_arg0`) and other attributes such as `tense`.

So the output above shows:

- Syntax: the sentence (S) is made of the noun phrase "He" (NP, c1) and the
  verb phrase "walks" (VP, c2).  The head daughter of the sentence is the
  verb phrase.
- Semantics: "walks" is a verbal predicate with one argument
  (`verb_arg1`); its first argument (`arg1`, the semantic subject) is the
  phrase c1, "He".

The identifiers in the examples are those of the actual output of each
sentence parsed alone (they are numbered through the input, so in the
output of several sentences they continue from the previous sentence).

## 2. Nouns

### Proper nouns

> John walks.

```
(S
    (NP[id=c1] (NX John[pred=noun_arg0] ) )
    (VP walks[pred=verb_arg1, tense=present, aspect=none, voice=active, aux=minus, arg1=c1] ) )
```

Syntax:

- The proper noun "John" is a nominal without a determiner (NX).
- With an empty determiner, it makes a noun phrase (NP).  The `schema` of
  this NP is `empty_spec_head`.
- The intransitive verb "walks" and its subject, the NP "John", make the
  sentence (S).
- The verb is in the present tense, active voice, and not an auxiliary
  (`aux=minus`).

Semantics:

- The proper noun, like other nouns, has the predicate type `noun_arg0`:
  it takes no arguments.
- The first argument (arg1) of "walks" is the subject, c1.

### Pronouns

> He walks.

```
(S
    (NP[id=c1] He[pred=noun_arg0] )
    (VP walks[pred=verb_arg1, arg1=c1] ) )
```

Syntax:

- The personal pronoun "He" makes a noun phrase (NP) by itself.

Semantics:

- The pronoun has the predicate type `noun_arg0`: it takes no arguments.

### Plural nouns and mass nouns

> Birds fly.

```
(S
    (NP[id=c1] (NX Birds[pred=noun_arg0] ) )
    (VP fly[pred=verb_arg1, arg1=c1] ) )
```

Syntax:

- The plural noun "Birds" is a nominal (NX).  Like a proper noun, it makes a
  noun phrase (NP) with an empty determiner.

Semantics:

- The noun has the predicate type `noun_arg0`.

Singular common nouns take a determiner: see [Determiners](#3-determiners).

### Noun-noun compounds

> Space shuttles explode.

```
(S
    (NP[id=c1]
        (NX (NP Space[pred=noun_arg1, arg1=c4] ) (NX[id=c4] shuttles ) ) )
    (VP explode[pred=verb_arg1, arg1=c1] ) )
```

Syntax:

- The modifying noun "Space" is a noun phrase (NP).
- It modifies the head noun "shuttles" (NX); together they make a nominal
  (NX).

Semantics:

- The modifying noun has the predicate type `noun_arg1`: its argument
  (arg1) is the head noun, c4.

### Nouns that take sentential complements

> The fact that John loves Mary is true.

```
(S
    (NP[id=c1]
        (DP The[pred=det_arg1, arg1=c3] )
        (NX[id=c3]
            (NX fact[pred=noun_arg2, arg2=c5] )
            (CP[id=c5, head=c6, sem_head=c7]
                (CX[id=c6] that[pred=comp_arg1, arg1=c7] )
                (S[id=c7]
                    (NP[id=c8] (NX John ) )
                    (VP
                        (VX loves[pred=verb_arg12, arg1=c8, arg2=c12] )
                        (NP[id=c12] (NX Mary ) ) ) ) ) ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c16] )
        (ADJP[id=c16] true[pred=adj_arg1, arg1=c1] ) ) )
```

Syntax:

- The complementizer "that" (CX) and the sentence "John loves Mary" make
  the complementizer phrase "that John loves Mary" (CP).  The syntactic head
  of the CP is "that" (c6), and its semantic head is the sentence (c7).
- The CP is the complement of the noun "fact"; together they make the
  nominal "fact that John loves Mary" (NX).

Semantics:

- The noun "fact" has the predicate type `noun_arg2`: its argument (arg2)
  is the CP, c5.
- The argument (arg1) of the complementizer "that" is the sentence "John
  loves Mary", c7.

### Temporal nouns

> John dies this afternoon.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VP[id=c4] dies[pred=verb_arg1, arg1=c1] )
        (NP
            (DP this[pred=det_arg1, arg1=c7] )
            (NX[id=c7] afternoon[pred=noun_arg1, arg1=c4] ) ) ) )
```

Syntax:

- The temporal noun phrase "this afternoon" (NP) modifies the verb phrase
  "dies"; together they make a verb phrase (VP).

Semantics:

- The temporal noun "afternoon" has the predicate type `noun_arg1`: its
  argument (arg1) is the verb phrase it modifies, c4.

### Gerunds

> Abandoning children is wrong.

```
(S
    (NP[id=c1]
        (NX
            (NX Abandoning[pred=verb_arg12, voice=active, arg1=unk, arg2=c4] )
            (NP[id=c4] (NX children ) ) ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c8] )
        (ADJP[id=c8] wrong[pred=adj_arg1, arg1=c1] ) ) )
```

Syntax:

- The gerund "Abandoning" takes its object, the NP "children", like a
  verb; together they make a nominal (NX), and then a noun phrase (NP).

Semantics:

- The gerund is a verbal predicate (`verb_arg12`).  Its first argument
  (arg1, the one who abandons) is not in the sentence, so it is unknown
  (`unk`).
- Its second argument (arg2, what is abandoned) is the object, c4.

(The Enju 2 manual used "Abandoning children increased"; Enju 3 parses
"Abandoning" in that sentence as a modifier of "children".)

A gerund with a possessive subject is in [Determiners](#gerunds-with-possessive-subjects).

### Apposition and parentheses

> Bush, the president, came.

```
(S
    (NP[id=c1]
        (NP[id=c2] (NX Bush ) )
        (PN
            (PN ,[pred=app_arg12, arg1=c2, arg2=c6] )
            (NP[id=c6]
                (DP the[pred=det_arg1, arg1=c8] )
                (NX[id=c8] president ) ) ) )
    (VP
        (PN ,[pred=punct_arg1, arg1=c11] )
        (VP[id=c11] came[pred=verb_arg1, arg1=c1] ) ) )
```

Syntax:

- The comma, with the second noun phrase "the president", makes a
  constituent (PN) that modifies the first noun phrase "Bush".
- The second comma attaches to the verb phrase "came".

Semantics:

- The comma of the apposition has the predicate type `app_arg12`: its arguments are the
  two noun phrases, "Bush" (arg1, c2) and "the president" (arg2, c6).
- The subject (arg1) of "came" is the whole noun phrase "Bush, the
  president", c1.

> John (my brother) left.

```
(S
    (NP[id=c1]
        (NX
            (NX[id=c3] John )
            (PN
                (PN
                    (PN ([pred=lparen_arg123, arg1=c3, arg2=c7, arg3=c10] )
                    (NP[id=c7]
                        (DP my[pred=det_arg1, arg1=c9] )
                        (NX[id=c9] brother ) ) )
                (PN[id=c10] ) ) ) ) )
    (VP left[pred=verb_arg1, arg1=c1] ) )
```

Syntax:

- The left parenthesis and "my brother" make a constituent (PN), and then,
  with the right parenthesis, the parenthetical "(my brother)" (PN).
- The parenthetical modifies "John"; together they make a noun phrase.

Semantics:

- The left parenthesis has the predicate type `lparen_arg123`: its first
  argument (arg1) is what the parenthetical attaches to, "John" (c3); the
  second (arg2) is the content of the parentheses, "my brother" (c7); and
  the third (arg3) is the right parenthesis (c10).
- The subject (arg1) of "left" is the whole noun phrase, c1.

## 3. Determiners

### Articles, demonstratives and quantifiers

> A man walks.

```
(S
    (NP[id=c1] (DP A[pred=det_arg1, arg1=c3] ) (NX[id=c3] man ) )
    (VP walks[pred=verb_arg1, arg1=c1] ) )
```

Syntax:

- The determiner "A" is a determiner phrase (DP).
- The common noun "man" is a nominal (NX).
- The determiner and the nominal make the noun phrase "A man" (NP; the
  schema is `spec_head`).

Semantics:

- The argument (arg1) of the determiner is the noun, c3.

Possessive adjectives ("my", "his", "your") are determiners, in the same
way.

### Possessive 's

> Mary's husband hates John.

```
(S
    (NP[id=c1]
        (DP
            (NP[id=c3] (NX Mary ) )
            (DX 's[pred=poss_arg12, arg1=c6, arg2=c3] ) )
        (NX[id=c6] husband ) )
    (VP
        (VX hates[pred=verb_arg12, arg1=c1, arg2=c9] )
        (NP[id=c9] (NX John ) ) ) )
```

Syntax:

- The possessive "'s" is DX.
- "'s" and the noun phrase "Mary" make the possessive "Mary's" (DP).
- The possessive and the noun "husband" make the NP "Mary's husband".

Semantics:

- "'s" has the predicate type `poss_arg12`.  Its first argument (arg1,
  the possessed) is the noun "husband", c6.
- Its second argument (arg2, the possessor) is the noun phrase "Mary", c3.

### Gerunds with possessive subjects

> Your walking me pleases me.

```
(S
    (NP[id=c1]
        (DP[id=c2] Your[pred=det_arg1, arg1=c3] )
        (NX[id=c3]
            (NX walking[pred=verb_arg12, arg1=c2, arg2=c5] )
            (NP[id=c5] me ) ) )
    (VP
        (VX pleases[pred=verb_arg12, arg1=c1, arg2=c8] )
        (NP[id=c8] me ) ) )
```

Syntax:

- The gerund "walking" and its object "me" make a nominal (NX).
- The possessive "Your" (DP) and the nominal make the noun phrase "Your
  walking me" (NP).

Semantics:

- The first argument (arg1, the walker) of the gerund "walking" is the
  possessive "Your", c2.
- The argument of the determiner "Your" is the nominal "walking me", c3.

## 4. Verbs

### Intransitive verbs

See [Proper nouns](#proper-nouns) ("John walks.").

### Transitive verbs

> John loves Mary.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX loves[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5] (NX Mary ) ) ) )
```

Syntax:

- The transitive verb "loves" is VX: a verb that still needs its object.
- The verb and its object, the NP "Mary", make the verb phrase "loves
  Mary" (VP; the schema is `head_comp`).
- The verb phrase and its subject "John" make the sentence (the schema is
  `subj_head`).

Semantics:

- The first argument (arg1, the lover) of the verb is the subject, c1.
- The second argument (arg2, the loved) is the object, c5.

### Ditransitive verbs

> John gives a flower to Mary.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX
            (VX gives[pred=verb_arg123, arg1=c1, arg2=c9, arg3=c6] )
            (NP[id=c6]
                (DP a[pred=det_arg1, arg1=c8] )
                (NX[id=c8] flower ) ) )
        (PP[id=c9, head=c10, sem_head=c11]
            (PX[id=c10] to[pred=dtv_arg2, arg2=c11] )
            (NP[id=c11] (NX Mary ) ) ) ) )
```

Syntax:

- The ditransitive verb "gives" and its direct object "a flower" make a
  verb (VX) that still needs the "to" phrase.
- This VX and the prepositional phrase "to Mary" make the verb phrase
  (VP).
- The syntactic head of the PP is "to" (c10), and its semantic head is
  "Mary" (c11).

Semantics:

- The verb has the predicate type `verb_arg123`.  arg1 (the giver) is
  "John", c1.
- arg2 (the one given to) is the prepositional phrase "to Mary", c9.
- arg3 (the thing given) is the direct object "a flower", c6.
- The "to" of the dative has the predicate type `dtv_arg2`: its argument
  (arg2) is "Mary", c11.

> John gives Mary a flower.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX
            (VX gives[pred=verb_arg123, arg1=c1, arg2=c6, arg3=c8] )
            (NP[id=c6] (NX Mary ) ) )
        (NP[id=c8]
            (DP a[pred=det_arg1, arg1=c10] )
            (NX[id=c10] flower ) ) ) )
```

Syntax:

- The verb "gives" and its indirect object "Mary" make a verb (VX).
- This VX and the direct object "a flower" make the verb phrase (VP).

Semantics:

- arg2 (the one given to) of the verb is the indirect object "Mary", c6.
- arg3 (the thing given) is the direct object "a flower", c8.

### Verbs that take sentential complements

> John discovers that Mary marries Bill.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX discovers[pred=verb_arg12, arg1=c1, arg2=c5] )
        (CP[id=c5, head=c6, sem_head=c7]
            (CX[id=c6] that[pred=comp_arg1, arg1=c7] )
            (S[id=c7]
                (NP[id=c8] (NX Mary ) )
                (VP
                    (VX marries[pred=verb_arg12, arg1=c8, arg2=c12] )
                    (NP[id=c12] (NX Bill ) ) ) ) ) ) )
```

Syntax:

- The complementizer "that" and the sentence "Mary marries Bill" make the
  complementizer phrase "that Mary marries Bill" (CP).
- The verb "discovers" and the CP make the verb phrase.

Semantics:

- arg2 (what is discovered) of the verb is the CP, c5.
- arg1 of the complementizer is the embedded sentence, c7.

### Verbs that take sentential subjects

> That Mary smiled surprised John.

```
(S
    (CP[id=c1, head=c2, sem_head=c3]
        (CX[id=c2] That[pred=comp_arg1, arg1=c3] )
        (S[id=c3]
            (NP[id=c4] (NX Mary ) )
            (VP smiled[pred=verb_arg1, arg1=c4] ) ) )
    (VP
        (VX surprised[pred=verb_arg12, arg1=c1, arg2=c9] )
        (NP[id=c9] (NX John ) ) ) )
```

Syntax:

- The complementizer "That" and the sentence "Mary smiled" make the
  sentential subject "That Mary smiled" (CP).
- The CP and the verb phrase "surprised John" make the sentence.

Semantics:

- arg1 of the verb "surprised" is the sentential subject, c1.

(The Enju 2 manual used "That Mary leaves Bill encourages John"; Enju 3
parses that sentence wrongly, with "That" as a subordinating conjunction
and "Bill" as the subject of "encourages".)

### Small clauses

V NP NP:

> Mary considers John a fool.

```
(S
    (NP[id=c1] (NX Mary ) )
    (VP
        (VX
            (VX considers[pred=verb_arg123, arg1=c1, arg2=c6, arg3=c8] )
            (NP[id=c6] (NX John ) ) )
        (NP[id=c8] (DP a[pred=det_arg1, arg1=c10] ) (NX[id=c10] fool ) ) ) )
```

Syntax:

- The verb "considers" and its first complement "John" make a verb (VX).
- This VX and the second complement "a fool" make the verb phrase.

Semantics:

- The verb has the predicate type `verb_arg123`.  Its arg2 is the first
  complement "John", c6, and its arg3 (the secondary predicate) is the
  second complement "a fool", c8.

V NP ADJP:

> Mary considers John foolish.

```
(S
    (NP[id=c1] (NX Mary ) )
    (VP
        (VX
            (VX considers[pred=verb_arg123, arg1=c1, arg2=c6, arg3=c8] )
            (NP[id=c6] (NX John ) ) )
        (ADJP[id=c8] foolish[pred=adj_arg1, arg1=c6] ) ) )
```

Syntax:

- The adjective "foolish" is the second complement of "considers".

Semantics:

- arg3 of "considers" is the adjective phrase, c8.
- The argument (arg1) of the adjective "foolish" is "John", c6.

V NP VP:

> John sees Mary steal his money.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX
            (VX sees[pred=verb_arg123, arg1=c1, arg2=c6, arg3=c8] )
            (NP[id=c6] (NX Mary ) ) )
        (VP[id=c8]
            (VX steal[pred=verb_arg12, arg1=c6, arg2=c10] )
            (NP[id=c10]
                (DP his[pred=det_arg1, arg1=c12] )
                (NX[id=c12] money ) ) ) ) )
```

Syntax:

- The verb "steal" and its object "his money" make the verb phrase "steal
  his money" (VP).
- The verb "sees" and the NP "Mary" make a verb (VX), and this VX and the
  verb phrase "steal his money" make the verb phrase.

Semantics:

- arg2 (what is seen) of "sees" is "Mary", c6, and arg3 is the verb phrase
  "steal his money", c8.
- arg1 (the thief) of "steal" is also "Mary", c6.

### Verbs that take infinitival complements

Subject control verbs:

> John tries to approach Mary.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX tries[pred=verb_arg12, arg1=c1, arg2=c5] )
        (CP[id=c5, head=c6, sem_head=c7]
            (CX[id=c6] to[pred=comp_arg1, arg1=c7] )
            (VP[id=c7]
                (VX approach[pred=verb_arg12, arg1=c1, arg2=c9] )
                (NP[id=c9] (NX Mary ) ) ) ) ) )
```

Syntax:

- The infinitival "to" is a complementizer (CX).
- "to" and the verb phrase "approach Mary" make the infinitival complement
  "to approach Mary" (CP).
- The control verb "tries" and the CP make the verb phrase.

Semantics:

- arg1 of the control verb is the subject "John", c1, and arg2 is the
  infinitival complement, c5.
- arg1 of "to" is the verb phrase "approach Mary", c7.
- arg1 of the verb "approach" is the subject of the control verb, "John",
  c1.

Object control verbs:

> Mary persuades John to become an entrepreneur.

```
(S
    (NP[id=c1] (NX Mary ) )
    (VP
        (VX
            (VX persuades[pred=verb_arg123, arg1=c1, arg2=c6, arg3=c8] )
            (NP[id=c6] (NX John ) ) )
        (CP[id=c8, head=c9, sem_head=c10]
            (CX[id=c9] to[pred=comp_arg1, arg1=c10] )
            (VP[id=c10]
                (VX become[pred=verb_arg12, arg1=c6, arg2=c12] )
                (NP[id=c12]
                    (DP an[pred=det_arg1, arg1=c14] )
                    (NX[id=c14] entrepreneur ) ) ) ) ) )
```

Syntax:

- The verb "persuades" and its object "John" make a verb (VX).
- This VX and the infinitival complement "to become an entrepreneur" (CP)
  make the verb phrase.

Semantics:

- arg2 of the object control verb "persuades" is its object "John", c6.
- arg3 of "persuades" is the infinitival complement, c8.
- arg1 of the verb "become" is the object of "persuades", "John", c6.
- arg1 of "to" is the verb phrase "become an entrepreneur", c10.

### Participial constructions

> Having stolen John's money, Mary left John.

```
(S
    (VP[head=c2, sem_head=c3]
        (VX[id=c2] Having[pred=aux_mod_arg12, mod=c11, arg1=c14, arg2=c3] )
        (VP[id=c3]
            (VX stolen[pred=verb_arg12, arg1=c14, arg2=c5] )
            (NP[id=c5]
                (DP
                    (NP[id=c7] (NX John ) )
                    (DX 's[pred=poss_arg12, arg1=c10, arg2=c7] ) )
                (NX[id=c10] money ) ) ) )
    (S[id=c11]
        (PN ,[pred=punct_arg1, arg1=c13] )
        (S[id=c13]
            (NP[id=c14] (NX Mary ) )
            (VP
                (VX left[pred=verb_arg12, arg1=c14, arg2=c18] )
                (NP[id=c18] (NX John ) ) ) ) ) )
```

Syntax:

- "Having" and its complement, the VP "stolen John's money", make the
  perfect participle phrase "Having stolen John's money" (VP).
- The participle phrase and the main clause ", Mary left John" make the
  sentence (the participle phrase modifies the main clause).

Semantics:

- "Having" has the predicate type `aux_mod_arg12`: an auxiliary verb that
  also modifies something.
- Its `mod` (what it modifies) is the main clause, c11.
- Its arg1 is the subject of the main clause, "Mary", c14, and its arg2 is
  the verb phrase "stolen John's money", c3.
- arg1 of "stolen" is also "Mary", c14.

## 5. Auxiliaries

### Modals

> John can walk.

```
(S
    (NP[id=c1] (NX John ) )
    (VP[head=c4, sem_head=c5]
        (VX[id=c4] can[pred=aux_arg12, aux=modal, arg1=c1, arg2=c5] )
        (VP[id=c5] walk[pred=verb_arg1, arg1=c1] ) ) )
```

Syntax:

- The modal verb "can" is VX, and is marked as a modal verb
  (`aux=modal`).
- The modal verb and the verb phrase "walk" make the verb phrase "can
  walk" (VP).  The syntactic head of this VP is "can" (c4), and its
  semantic head is "walk" (c5).
- The verb phrase "can walk" and its subject "John" make the sentence.

Semantics:

- Auxiliary verbs have the predicate type `aux_arg12`.  arg1 of the modal
  verb is the subject, c1.
- arg2 of the modal verb is the verb phrase, c5.
- arg1 of the main verb "walk" is the subject, c1.

### Progressives

> John is sleeping.

```
(S
    (NP[id=c1] (NX John ) )
    (VP[head=c4, sem_head=c5]
        (VX[id=c4] is[pred=aux_arg12, aux=be, arg1=c1, arg2=c5] )
        (VP[id=c5] sleeping[pred=verb_arg1, tense=present, aspect=progressive, voice=active, arg1=c1] ) ) )
```

Syntax:

- "is" is marked as the auxiliary "be" (`aux=be`).
- The auxiliary has no tense: the tense and aspect of the verb phrase are
  given to the main verb.
- The main verb "sleeping" is marked for the present tense and the
  progressive aspect.

### Perfects

> John has slept.

```
(S
    (NP[id=c1] (NX John ) )
    (VP[head=c4, sem_head=c5]
        (VX[id=c4] has[pred=aux_arg12, aux=have, arg1=c1, arg2=c5] )
        (VP[id=c5] slept[pred=verb_arg1, tense=present, aspect=perfect, voice=active, arg1=c1] ) ) )
```

Syntax:

- "has" is marked as the auxiliary "have" (`aux=have`).
- The main verb "slept" is marked for the perfect aspect.

### Perfect progressives

> John has been sleeping.

```
(S
    (NP[id=c1] (NX John ) )
    (VP[head=c4, sem_head=c5]
        (VX[id=c4] has[pred=aux_arg12, aux=have, arg1=c1, arg2=c5] )
        (VP[id=c5, head=c6, sem_head=c7]
            (VX[id=c6] been[pred=aux_arg12, aux=be, arg1=c1, arg2=c7] )
            (VP[id=c7] sleeping[pred=verb_arg1, tense=present, aspect=perfect-progressive, voice=active, arg1=c1] ) ) ) )
```

Syntax:

- "has" is marked as the auxiliary "have", and "been" as the auxiliary
  "be".
- The main verb "sleeping" is marked for the perfect-progressive aspect.

### Passives

> John is poisoned.

```
(S
    (NP[id=c1] (NX John ) )
    (VP[head=c4, sem_head=c5]
        (VX[id=c4] is[pred=aux_arg12, aux=be, arg1=c1, arg2=c5] )
        (VP[id=c5] poisoned[pred=verb_arg12, tense=present, aspect=none, voice=passive, arg1=unk, arg2=c1] ) ) )
```

Syntax:

- The passive auxiliary "is" is marked as the auxiliary "be".
- The main verb "poisoned" is marked for the passive voice.

Semantics:

- arg1 (the poisoner) of the main verb is unknown.
- arg2 (the one poisoned) of the main verb is the grammatical subject, c1.

With a "by" phrase:

> John was poisoned by Mary.

```
(S
    (NP[id=c1] (NX John ) )
    (VP[head=c4, sem_head=c5]
        (VX[id=c4] was[pred=aux_arg12, arg1=c1, arg2=c5] )
        (VP[id=c5]
            (VX poisoned[pred=verb_arg12, arg1=c7, arg2=c1] )
            (PP[id=c7, head=c8, sem_head=c9]
                (PX[id=c8] by[pred=lgs_arg2, arg2=c9] )
                (NP[id=c9] (NX Mary ) ) ) ) ) )
```

Syntax:

- "by" and "Mary" make a prepositional phrase (PP) whose syntactic head is
  "by" (c8) and semantic head is "Mary" (c9).

Semantics:

- arg1 of "poisoned" is the "by" phrase, c7.
- "by" has the predicate type `lgs_arg2` (logical subject): its arg2 is
  "Mary", c9.

### Do

> John did not sleep.

```
(S
    (NP[id=c1] (NX John ) )
    (VP[head=c4, sem_head=c7]
        (VX[id=c4]
            (VX did[pred=aux_arg12, aux=do, arg1=c1, arg2=c7] )
            (ADVP not[pred=adj_arg1, arg1=c7] ) )
        (VP[id=c7] sleep[pred=verb_arg1, tense=past, aspect=none, arg1=c1] ) ) )
```

Syntax:

- "did" is marked as the auxiliary "do".
- "did not" makes a verb (VX) that is not a usual constituent: the adverb
  "not" modifies the auxiliary.
- "did not" and the verb "sleep" make the verb phrase "did not sleep".
- The main verb "sleep" gets the past tense of "did".

Semantics:

- arg1 of "did" is the subject, c1, and arg2 is the verb phrase "sleep",
  c7.
- arg1 of "not" is the verb phrase "sleep", c7.
- arg1 of "sleep" is the subject, c1.

## 6. Prepositions and particles

### Prepositions

> He talks to Mary.

```
(S
    (NP[id=c1] He )
    (VP
        (VP[id=c3] talks[pred=verb_arg1, arg1=c1] )
        (PP
            (PX to[pred=prep_arg12, arg1=c3, arg2=c6] )
            (NP[id=c6] (NX Mary ) ) ) ) )
```

Syntax:

- The preposition "to" is PX.
- The preposition and its object, the NP "Mary", make the prepositional
  phrase "to Mary" (PP).
- The prepositional phrase modifies the verb phrase "talks".

Semantics:

- The preposition has the predicate type `prep_arg12`.  Its arg1 is the
  verb phrase that it modifies, c3.
- Its arg2 is its object "Mary", c6.

### Particles

> John makes up the story.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX
            (VX[id=c5] makes[pred=verb_arg12, arg1=c1, arg2=c7] )
            (PRT up[pred=adj_arg1, arg1=c5] ) )
        (NP[id=c7]
            (DP the[pred=det_arg1, arg1=c9] )
            (NX[id=c9] story ) ) ) )
```

Syntax:

- The particle "up" is PRT.
- The particle and the verb "makes" make the two-word verb "makes up"
  (VX).
- The two-word verb and its object "the story" make the verb phrase.

Semantics:

- arg1 of the particle is the verb "makes", c5.
- arg2 of the verb "makes" is the object "the story", c7.

## 7. Adjectives

### Attributive adjectives

> Mary loves a white man.

```
(S
    (NP[id=c1] (NX Mary ) )
    (VP
        (VX loves[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5]
            (DP a[pred=det_arg1, arg1=c7] )
            (NX[id=c7]
                (ADJP white[pred=adj_arg1, arg1=c9] )
                (NX[id=c9] man ) ) ) ) )
```

Syntax:

- The adjective "white" is ADJP.
- The adjective and the noun "man" make the nominal "white man" (NX).
- The nominal and the determiner "a" make the noun phrase "a white man".

Semantics:

- arg1 of the adjective is the noun "man", c9.

### Predicative adjectives

See [Adjectival predicates](#adjectival-predicates).

### Comparatives

> John is older than Mary.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c5] )
        (ADJP[id=c5]
            (ADJP[id=c6] older[pred=adj_arg1, arg1=c1] )
            (PP
                (PX than[pred=prep_arg12, arg1=c6, arg2=c9] )
                (NP[id=c9] (NX Mary ) ) ) ) ) )
```

Syntax:

- "than" is a preposition (PX).
- "than" and its object, the NP "Mary", make a prepositional phrase (PP).
- The prepositional phrase and the adjective "older" make the adjective
  phrase "older than Mary".

Semantics:

- arg1 of "older" is the subject "John", c1.
- arg1 of "than" is the adjective "older", c6, and arg2 is "Mary", c9.

### Superlatives

> John is the richest man.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5]
            (DP the[pred=det_arg1, arg1=c7] )
            (NX[id=c7]
                (ADJP richest[pred=adj_arg1, arg1=c9] )
                (NX[id=c9] man ) ) ) ) )
```

Syntax:

- The superlative adjective "richest" and the noun "man" make a nominal
  (NX).
- The nominal and the determiner "the" make the noun phrase "the richest
  man".

Semantics:

- arg1 of "richest" is the noun "man", c9.

### Adjectives with extraposed sentential complements

> It is obvious that John is a fool.

```
(S
    (NP It[pred=it_arg1, arg1=c6] )
    (VP
        (VX
            (VX is[pred=verb_arg12, arg1=c6, arg2=c5] )
            (ADJP[id=c5] obvious[pred=adj_arg1, arg1=c6] ) )
        (CP[id=c6, head=c7, sem_head=c8]
            (CX[id=c7] that[pred=comp_arg1, arg1=c8] )
            (S[id=c8]
                (NP[id=c9] (NX John ) )
                (VP
                    (VX is[pred=verb_arg12, arg1=c9, arg2=c13] )
                    (NP[id=c13]
                        (DP a[pred=det_arg1, arg1=c15] )
                        (NX[id=c15] fool ) ) ) ) ) ) )
```

Syntax:

- The copula "is" and the adjective "obvious" make a verb (VX).
- This VX and the sentential complement "that John is a fool" make the
  verb phrase "is obvious that John is a fool".
- The verb phrase and the expletive "It" make the sentence.

Semantics:

- arg1 of the adjective "obvious" is the sentential complement "that John
  is a fool", c6.
- The expletive "It" has the predicate type `it_arg1`: its arg1 is also
  the sentential complement, c6.
- arg1 of the copula "is" is the sentential complement, c6, and its arg2
  is the adjective, c5.

### Adjectives that take infinitival complements

> John is able to walk.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c5] )
        (ADJP[id=c5]
            (ADJX able[pred=adj_arg12, arg1=c1, arg2=c7] )
            (CP[id=c7, head=c8, sem_head=c9]
                (CX[id=c8] to[pred=comp_arg1, arg1=c9] )
                (VP[id=c9] walk[pred=verb_arg1, arg1=c1] ) ) ) ) )
```

Syntax:

- The adjective "able" is ADJX: it still needs its complement.
- The adjective and its infinitival complement "to walk" (CP) make the
  adjective phrase "able to walk" (ADJP).

Semantics:

- The adjective has the predicate type `adj_arg12`.  Its arg1 is "John",
  c1, and its arg2 is the infinitive "to walk", c7.
- arg1 of "walk" is "John", c1.

## 8. Adverbs

### Adverbs after verbs

> John loves Mary deeply.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VP[id=c4]
            (VX loves[pred=verb_arg12, arg1=c1, arg2=c6] )
            (NP[id=c6] (NX Mary ) ) )
        (ADVP deeply[pred=adj_arg1, arg1=c4] ) ) )
```

Syntax:

- The adverb "deeply" is ADVP.
- The adverb modifies the verb phrase "loves Mary"; together they make
  another verb phrase.

Semantics:

- Adverbs, like adjectives, have the predicate type `adj_arg1`.  arg1 of
  the adverb is the verb phrase "loves Mary", c4.

### Adverbs before verbs

> Mary rarely sees John.

```
(S
    (NP[id=c1] (NX Mary ) )
    (VP
        (ADVP rarely[pred=adj_arg1, arg1=c5] )
        (VP[id=c5]
            (VX sees[pred=verb_arg12, arg1=c1, arg2=c7] )
            (NP[id=c7] (NX John ) ) ) ) )
```

Syntax:

- The adverb "rarely" and the verb phrase "sees John" make another verb
  phrase.

Semantics:

- arg1 of the adverb is the verb phrase "sees John", c5.

### Adverbs that modify adjectives

> Mary marries a very rich man.

```
(S
    (NP[id=c1] (NX Mary ) )
    (VP
        (VX marries[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5]
            (DP a[pred=det_arg1, arg1=c7] )
            (NX[id=c7]
                (ADJP
                    (ADVP very[pred=adj_arg1, arg1=c10] )
                    (ADJP[id=c10] rich[pred=adj_arg1, arg1=c11] ) )
                (NX[id=c11] man ) ) ) ) )
```

Syntax:

- The adverb "very" and the adjective "rich" make the adjective phrase
  "very rich" (ADJP).

Semantics:

- arg1 of the adverb "very" is the adjective "rich", c10.

### Sentence-initial adverbs

> Unfortunately, John marries Mary.

```
(S
    (ADVP Unfortunately[pred=adj_arg1, arg1=c2] )
    (S[id=c2]
        (PN ,[pred=punct_arg1, arg1=c4] )
        (S[id=c4]
            (NP[id=c5] (NX John ) )
            (VP
                (VX marries[pred=verb_arg12, arg1=c5, arg2=c9] )
                (NP[id=c9] (NX Mary ) ) ) ) ) )
```

Syntax:

- The comma attaches to the sentence "John marries Mary"; together they
  make a sentence (S).
- The adverb "Unfortunately" and this sentence make another sentence.

Semantics:

- arg1 of the adverb is the sentence ", John marries Mary", c2.
- The comma has the predicate type `punct_arg1`: its arg1 is the sentence
  it attaches to, c4.

## 9. Copulas

### Adjectival predicates

> John is strange.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX is[pred=verb_arg12, aux=copular, tense=present, arg1=c1, arg2=c5] )
        (ADJP[id=c5] strange[pred=adj_arg1, arg1=c1] ) ) )
```

Syntax:

- The copula "is" is VX, and is marked as `aux=copular`.  Unlike the
  auxiliaries, the copula has a tense.
- The copula and its predicative complement, the adjective "strange",
  make the verb phrase "is strange".

Semantics:

- The copula is a verbal predicate (`verb_arg12`).  Its arg1 is the
  subject "John", c1, and its arg2 is the predicative complement
  "strange", c5.
- arg1 of the adjective "strange" is also the subject, c1.

### Prepositional predicates

> John is in China.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c5] )
        (PP[id=c5]
            (PX in[pred=prep_arg12, arg1=c1, arg2=c7] )
            (NP[id=c7] (NX China ) ) ) ) )
```

Syntax:

- The copula and its predicative complement, the PP "in China", make the
  verb phrase "is in China".

Semantics:

- arg2 of the copula is the prepositional phrase "in China", c5.
- arg1 of the preposition "in" is the subject "John", c1.

### Clausal predicates

> The plan is that you write the report.

```
(S
    (NP[id=c1] (DP The[pred=det_arg1, arg1=c3] ) (NX[id=c3] plan ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c6] )
        (CP[id=c6, head=c7, sem_head=c8]
            (CX[id=c7] that[pred=comp_arg1, arg1=c8] )
            (S[id=c8]
                (NP[id=c9] you )
                (VP
                    (VX write[pred=verb_arg12, arg1=c9, arg2=c12] )
                    (NP[id=c12]
                        (DP the[pred=det_arg1, arg1=c14] )
                        (NX[id=c14] report ) ) ) ) ) ) )
```

Syntax:

- The complementizer "that" and the sentence "you write the report" make
  the CP "that you write the report".
- The copula and the CP make the verb phrase.

Semantics:

- arg2 of the copula is the CP, c6.
- arg1 of the complementizer is the embedded sentence, c8.

### Identity

> Jesus is Christ.

```
(S
    (NP[id=c1] (NX Jesus ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5] (NX Christ ) ) ) )
```

Syntax:

- The copula and the NP "Christ" make the verb phrase "is Christ".

Semantics:

- arg1 of the copula is the subject "Jesus", c1, and arg2 is "Christ", c5.

### Expletive "there"

> There is a man dying.

```
(S
    (NP[id=c1] There[pred=there_arg0] )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c4] )
        (NP[id=c4]
            (DP a[pred=det_arg1, arg1=c6] )
            (NX[id=c6]
                (NX[id=c7] man )
                (VP dying[pred=verb_arg1, arg1=c7] ) ) ) ) )
```

Syntax:

- The expletive "There" is a noun phrase (NP).
- The copula takes one complement, the noun phrase "a man dying"; the verb
  phrase "dying" modifies the noun "man".

Semantics:

- "There" has the predicate type `there_arg0`, and is arg1 of the copula.
- arg2 of the copula is "a man dying", c4.
- arg1 of "dying" is the noun "man", c7.

## 10. Relative clauses

### Object relatives with a wh-word

> John is the man who Mary loves.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5]
            (DP the[pred=det_arg1, arg1=c7] )
            (NX[id=c7]
                (NX[id=c8] man )
                (S-REL
                    (NP-REL who[pred=relative_arg1, arg1=c8] )
                    (S-TRACE
                        (NP[id=c12] (NX Mary ) )
                        (VP-TRACE loves[pred=verb_arg12, arg1=c12, arg2=c8] ) ) ) ) ) ) )
```

Syntax:

- The relative pronoun "who" is a noun phrase with a relativizer (NP-REL).
- The verb "loves" lacks its object: it makes a verb phrase with a trace
  (VP-TRACE) by itself.
- This verb phrase and its subject "Mary" make a sentence with a trace
  (S-TRACE).
- The relative pronoun and the S-TRACE make the relative clause "who Mary
  loves" (S-REL; the schema is `filler_head`).
- The noun "man" and the relative clause make a nominal (NX; the schema is
  `head_relative`).

Semantics:

- The relative pronoun has the predicate type `relative_arg1`: its arg1 is
  the noun "man", c8.
- arg2 (the loved) of "loves" is relativized: it is the noun "man", c8.

### Relatives without a relative pronoun

> John is the man Mary loves.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5]
            (DP the[pred=det_arg1, arg1=c7] )
            (NX[id=c7]
                (NX[id=c8] man )
                (S-REL
                    (S-TRACE
                        (NP[id=c11] (NX Mary ) )
                        (VP-TRACE loves[pred=verb_arg12, arg1=c11, arg2=c8] ) ) ) ) ) ) )
```

Syntax:

- The sentence with a trace "Mary loves" makes a relative clause (S-REL)
  by itself (the schema is `empty_filler_head`).

Semantics:

- arg2 of "loves" is the noun "man", c8.

### Subject relatives

> John is the man who loves Mary.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5]
            (DP the[pred=det_arg1, arg1=c7] )
            (NX[id=c7]
                (NX[id=c8] man )
                (S-REL
                    (NP-REL who[pred=relative_arg1, arg1=c8] )
                    (VP
                        (VX loves[pred=verb_arg12, arg1=c8, arg2=c13] )
                        (NP[id=c13] (NX Mary ) ) ) ) ) ) ) )
```

Syntax:

- The relative pronoun "who" and the verb phrase "loves Mary" make the
  relative clause "who loves Mary" (S-REL).

Semantics:

- arg1 (the lover) of "loves" is relativized: it is the noun "man", c8.

### Free relatives

> I see what I eat.

```
(S
    (NP[id=c1] I )
    (VP
        (VX see[pred=verb_arg12, arg1=c1, arg2=c6] )
        (NP
            (S-FREL
                (NP-FREL[id=c6] what )
                (S-TRACE
                    (NP[id=c8] I )
                    (VP-TRACE eat[pred=verb_arg12, arg1=c8, arg2=c6] ) ) ) ) ) )
```

Syntax:

- "what" and the sentence with a trace "I eat" make a free relative clause
  (S-FREL).
- The free relative clause makes a noun phrase (NP) by itself (the schema
  is `free_relative`).

Semantics:

- arg2 (what is seen) of "see" is "what", c6.
- arg2 (what is eaten) of "eat" is also "what", c6.

### Infinitival relatives

> The book to be read is lost.

```
(S
    (NP[id=c1]
        (DP The[pred=det_arg1, arg1=c3] )
        (NX[id=c3]
            (NX[id=c4] book )
            (CP[head=c6, sem_head=c7]
                (CX[id=c6] to[pred=comp_mod_arg1, mod=c4, arg1=c7] )
                (VP[id=c7, head=c8, sem_head=c9]
                    (VX[id=c8] be[pred=aux_arg12, arg1=c4, arg2=c9] )
                    (VP[id=c9] read[pred=verb_arg12, arg1=unk, arg2=c4] ) ) ) ) )
    (VP[head=c11, sem_head=c12]
        (VX[id=c11] is[pred=aux_arg12, arg1=c1, arg2=c12] )
        (VP[id=c12] lost[pred=verb_arg12, arg1=unk, arg2=c1] ) ) )
```

Syntax:

- The infinitival relative clause "to be read" (CP) and the noun "book"
  make the nominal "book to be read" (NX).

Semantics:

- The infinitival "to" here has the predicate type `comp_mod_arg1`: its
  `mod` is the noun it modifies, "book", c4, and its arg1 is the verb
  phrase "be read", c7.
- arg2 (what is read) of "read" is "book", c4, and its arg1 (the reader) is
  unknown.
- "is lost" is analyzed as a passive: arg2 of "lost" is the subject "The
  book to be read", c1.

### Reduced relatives

> Children killed in the street are orphans.

```
(S
    (NP[id=c1]
        (NX
            (NX[id=c3] Children )
            (VP
                (VP[id=c5] killed[pred=verb_arg12, arg1=unk, arg2=c3] )
                (PP
                    (PX in[pred=prep_arg12, arg1=c5, arg2=c8] )
                    (NP[id=c8]
                        (DP the[pred=det_arg1, arg1=c10] )
                        (NX[id=c10] street ) ) ) ) ) )
    (VP
        (VX are[pred=verb_arg12, arg1=c1, arg2=c13] )
        (NP[id=c13] (NX orphans ) ) ) )
```

Syntax:

- A reduced relative clause is a verb phrase that modifies a noun: the
  noun "Children" and the verb phrase "killed in the street" make a nominal
  (NX), which makes a noun phrase (NP).

Semantics:

- arg2 of "killed" is "Children", c3.
- arg1 of "are" is the noun phrase "Children killed in the street", c1.

### Extraction from an embedded subject

> I wonder who you think loves her.

```
(S
    (NP[id=c1] I )
    (VP
        (VX wonder[pred=verb_arg12, arg1=c1, arg2=c6] )
        (NP
            (S-FREL
                (NP-FREL[id=c6] who )
                (S-TRACE
                    (NP[id=c8] you )
                    (VP-TRACE
                        (VX-TRACE think[pred=verb_arg12, arg1=c8, arg2=c11] )
                        (VP[id=c11]
                            (VX loves[pred=verb_arg12, arg1=c6, arg2=c13] )
                            (NP[id=c13] her ) ) ) ) ) ) ) )
```

Syntax:

- The verb "think" takes the verb phrase "loves her", whose subject is
  extracted: the verb is VX-TRACE, and "think loves her" is VP-TRACE.

Semantics:

- arg2 of "think" is the verb phrase "loves her", c11.
- arg1 (the lover) of "loves" is "who", c6.

### It-clefts

> It is Mary that John loves.

```
(S
    (NP It[pred=it_arg1, arg1=c7] )
    (VP
        (VX
            (VX is[pred=verb_arg12, arg1=c7, arg2=c5] )
            (NP[id=c5] (NX Mary ) ) )
        (S-REL[id=c7]
            (NP-REL that[pred=relative_arg1, arg1=c5] )
            (S-TRACE
                (NP[id=c10] (NX John ) )
                (VP-TRACE loves[pred=verb_arg12, arg1=c10, arg2=c5] ) ) ) ) )
```

Syntax:

- The expletive "It" is a noun phrase (NP).
- The copula and "Mary" make a verb (VX), and this VX and the relative
  clause "that John loves" (S-REL) make the verb phrase.

Semantics:

- arg2 (the loved) of "loves" is "Mary", c5, through the relative pronoun
  "that" (`relative_arg1`, whose arg1 is "Mary", c5).
- arg1 of "It" (`it_arg1`) and of the copula is the relative clause, c7,
  and arg2 of the copula is "Mary", c5.

### Pseudo-clefts

> What Mary loves is money.

```
(S
    (NP
        (S-FREL
            (NP-FREL[id=c3] What )
            (S-TRACE
                (NP[id=c5] (NX Mary ) )
                (VP-TRACE loves[pred=verb_arg12, arg1=c5, arg2=c3] ) ) ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c3, arg2=c10] )
        (NP[id=c10] (NX money ) ) ) )
```

Syntax:

- "What" and the sentence with a trace "Mary loves" make a free relative
  clause (S-FREL), which makes a noun phrase.
- The noun phrase and the verb phrase "is money" make the sentence.

Semantics:

- arg2 (the loved) of "loves" is "What", c3.
- arg1 of the copula "is" is also "What", c3.

## 11. Connectives

### Coordinating conjunctions: two conjuncts

> John loves Mary and Mary loves John.

```
(S-COOD[head=c1, sem_head=c8]
    (S[id=c1]
        (NP[id=c2] (NX John ) )
        (VP
            (VX loves[pred=verb_arg12, arg1=c2, arg2=c6] )
            (NP[id=c6] (NX Mary ) ) ) )
    (COOD[id=c8]
        (CONJP and[pred=coord_arg12, arg1=c1, arg2=c10] )
        (S[id=c10]
            (NP[id=c11] (NX Mary ) )
            (VP
                (VX loves[pred=verb_arg12, arg1=c11, arg2=c15] )
                (NP[id=c15] (NX John ) ) ) ) ) )
```

Syntax:

- The coordinating conjunction "and" is CONJP.
- The conjunction and the right conjunct, the sentence "Mary loves John",
  make a constituent (COOD; the schema is `coord_right`).
- The left conjunct, the sentence "John loves Mary", and the COOD make the
  coordinated sentence (S-COOD; the schema is `coord_left`).  Its syntactic
  head is the left conjunct (c1), and its semantic head is the COOD (c8).

Semantics:

- "and" has the predicate type `coord_arg12`.  Its arg1 is the left
  conjunct, c1, and its arg2 is the right conjunct, c10.

The same holds for the coordination of other categories: in "John likes
apples and oranges", "apples and oranges" is NX-COOD.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX likes[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5]
            (NX-COOD[head=c7, sem_head=c8]
                (NX[id=c7] apples )
                (COOD[id=c8]
                    (CONJP and[pred=coord_arg12, arg1=c7, arg2=c10] )
                    (NX[id=c10] oranges ) ) ) ) ) )
```

### Coordinating conjunctions: three conjuncts

> They walk, I run and you crawl.

```
(S-COOD[head=c1, sem_head=c10]
    (S-COOD[id=c1, head=c2, sem_head=c5]
        (S[id=c2]
            (NP[id=c3] They )
            (VP walk[pred=verb_arg1, arg1=c3] ) )
        (COOD[id=c5]
            (CONJP ,[pred=coord_arg12, arg1=c2, arg2=c7] )
            (S[id=c7]
                (NP[id=c8] I )
                (VP run[pred=verb_arg1, arg1=c8] ) ) ) )
    (COOD[id=c10]
        (CONJP and[pred=coord_arg12, arg1=c1, arg2=c12] )
        (S[id=c12]
            (NP[id=c13] you )
            (VP crawl[pred=verb_arg1, arg1=c13] ) ) ) )
```

Syntax:

- The comma is a coordinating conjunction (CONJP).
- The comma and the conjunct "I run" make a COOD, and the first conjunct
  "They walk" and this COOD make the coordinated sentence "They walk, I
  run" (S-COOD).
- "and" and the last conjunct "you crawl" make a COOD, and the coordinated
  sentence "They walk, I run" and this COOD make the whole coordinated
  sentence.

Semantics:

- arg1 of the comma is "They walk", c2, and arg2 is "I run", c7.
- arg1 of "and" is "They walk, I run", c1, and arg2 is "you crawl", c12.

(The Enju 2 manual showed the coordination of three conjuncts as right
branching: "They walk" and ", I run and you crawl".  Enju 3 makes it left
branching, as above.)

### Gapping

> John likes apples, and Mary oranges.

```
(S
    (S[id=c1]
        (NP[id=c2] (NX John ) )
        (VP
            (VX likes[pred=verb_arg12, arg1=c2, arg2=c6] )
            (NP[id=c6] (NX apples ) ) ) )
    (CONJP
        (CONJX
            (CONJX
                (PN ,[pred=punct_arg1, arg1=c12] )
                (CONJX[id=c12] and[pred=gap_mod_arg12, mod=c1, arg1=c13, arg2=c15] ) )
            (NP[id=c13] (NX Mary ) ) )
        (NP[id=c15] (NX oranges ) ) ) )
```

Syntax:

- In the second conjunct, the verb "likes" is left out (gapped).  The
  conjunction "and" takes the remnants "Mary" and "oranges" as its
  complements; the comma attaches to it.
- The conjunction with its complements (CONJP) modifies the first conjunct
  "John likes apples".

Semantics:

- The conjunction has the predicate type `gap_mod_arg12`: its `mod` is the
  first conjunct, c1, and its arg1 and arg2 are the remnants "Mary" (c13)
  and "oranges" (c15).  The relation between the gapped verb and the
  remnants is not shown.

Gapping is new in Enju 3.

### Subordinating conjunctions: the subordinate clause first

> When John has money, Mary loves him.

```
(S
    (SCP
        (SCX When[pred=conj_arg12, arg1=c10, arg2=c3] )
        (S[id=c3]
            (NP[id=c4] (NX John ) )
            (VP
                (VX has[pred=verb_arg12, arg1=c4, arg2=c8] )
                (NP[id=c8] (NX money ) ) ) ) )
    (S[id=c10]
        (PN ,[pred=punct_arg1, arg1=c12] )
        (S[id=c12]
            (NP[id=c13] (NX Mary ) )
            (VP
                (VX loves[pred=verb_arg12, arg1=c13, arg2=c17] )
                (NP[id=c17] him ) ) ) ) )
```

Syntax:

- The subordinating conjunction "When" is SCX.
- The subordinating conjunction and the clause "John has money" make the
  subordinate clause "When John has money" (SCP).
- The comma attaches to the main clause "Mary loves him"; together they
  make a sentence (S).
- The subordinate clause and this sentence make the whole sentence.

Semantics:

- The subordinating conjunction has the predicate type `conj_arg12`.  Its
  arg1 is the main clause ", Mary loves him", c10.
- Its arg2 is the subordinate clause "John has money", c3.

### Subordinating conjunctions: the subordinate clause last

> John loved Mary when she was young.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VP[id=c4]
            (VX loved[pred=verb_arg12, arg1=c1, arg2=c6] )
            (NP[id=c6] (NX Mary ) ) )
        (SCP
            (SCX when[pred=conj_arg12, arg1=c4, arg2=c10] )
            (S[id=c10]
                (NP[id=c11] she )
                (VP
                    (VX was[pred=verb_arg12, arg1=c11, arg2=c14] )
                    (ADJP[id=c14] young[pred=adj_arg1, arg1=c11] ) ) ) ) ) )
```

Syntax:

- The subordinate clause and the verb phrase "loved Mary" make the verb
  phrase "loved Mary when she was young".

Semantics:

- arg1 of "when" is the verb phrase "loved Mary", c4.
- arg2 of "when" is the subordinate clause "she was young", c10.

## 12. Interrogatives

### Yes/no questions

> Will John marry Mary?

```
(S-INV-Q[head=c1, sem_head=c5]
    (VX[id=c1]
        (VX Will[pred=aux_arg12, arg1=c3, arg2=c5] )
        (NP[id=c3] (NX John ) ) )
    (VP[id=c5]
        (VX marry[pred=verb_arg12, arg1=c3, arg2=c7] )
        (NP[id=c7] (NX Mary ) ) ) )
```

Syntax:

- "Will John" is not a usual constituent: the auxiliary and the subject
  make a verb (VX).
- "Will John" and the verb phrase "marry Mary" make the question (S-INV-Q:
  subject-verb inversion, interrogative).

Semantics:

- arg1 of "Will" and of "marry" is "John", c3.

### Questions about the subject

> Who loves Mary?

```
(S-WH
    (NP-WH[id=c1] Who )
    (VP
        (VX loves[pred=verb_arg12, arg1=c1, arg2=c4] )
        (NP[id=c4] (NX Mary ) ) ) )
```

Syntax:

- The wh-word "Who" is NP-WH.
- "Who" and the verb phrase "loves Mary" make the question (S-WH).

Semantics:

- arg1 (the lover) of "loves" is "Who", c1.

### Questions about the object

> Who does Mary love?

```
(S-INV-Q-WH
    (NP-WH[id=c1] Who )
    (S-INV-Q-TRACE[head=c3, sem_head=c7]
        (VX[id=c3]
            (VX does[pred=aux_arg12, arg1=c5, arg2=c7] )
            (NP[id=c5] (NX Mary ) ) )
        (VP-TRACE[id=c7] love[pred=verb_arg12, arg1=c5, arg2=c1] ) ) )
```

Syntax:

- The verb "love" lacks its object: it makes a verb phrase with a trace
  (VP-TRACE) by itself.
- "does Mary" (VX) and the VP-TRACE make the question with a trace "does
  Mary love" (S-INV-Q-TRACE).
- The wh-word and this question make the question "Who does Mary love"
  (S-INV-Q-WH; the schema is `filler_head`).

Semantics:

- arg2 (the loved) of "love" is "Who", c1.

### Questions about other positions

> When will John marry Mary?

```
(S-INV-Q-WH
    (ADVP-WH When[pred=adj_arg1, arg1=c2] )
    (S-INV-Q[id=c2, head=c3, sem_head=c7]
        (VX[id=c3]
            (VX will[pred=aux_arg12, arg1=c5, arg2=c7] )
            (NP[id=c5] (NX John ) ) )
        (VP[id=c7]
            (VX marry[pred=verb_arg12, arg1=c5, arg2=c9] )
            (NP[id=c9] (NX Mary ) ) ) ) )
```

Syntax:

- The wh-word "When" is ADVP-WH.
- "When" and the question "will John marry Mary" (S-INV-Q) make the
  question.

Semantics:

- arg1 of "When" is the question "will John marry Mary", c2.

### Which

> Which car does she like?

```
(S-INV-Q-WH
    (NP-WH[id=c1]
        (DP-WH Which[pred=det_arg1, arg1=c3] )
        (NX[id=c3] car ) )
    (S-INV-Q-TRACE[head=c5, sem_head=c8]
        (VX[id=c5]
            (VX does[pred=aux_arg12, arg1=c7, arg2=c8] )
            (NP[id=c7] she ) )
        (VP-TRACE[id=c8] like[pred=verb_arg12, arg1=c7, arg2=c1] ) ) )
```

Syntax:

- The wh-word "Which" is a determiner (DP-WH), and it makes the noun
  phrase "Which car" (NP-WH) with "car".
- "like" lacks its object (VP-TRACE); "does she like" is S-INV-Q-TRACE.
- "Which car" and "does she like" make the question.

Semantics:

- arg1 of "Which" is the noun "car", c3.
- arg2 of "like" is the noun phrase "Which car", c1.

## 13. Other constructions

### Topicalization

> Mary, John loves.

```
(S
    (NP[id=c1] (NX Mary ) )
    (S-TRACE
        (PN ,[pred=punct_arg1, arg1=c5] )
        (S-TRACE[id=c5]
            (NP[id=c6] (NX John ) )
            (VP-TRACE loves[pred=verb_arg12, arg1=c6, arg2=c1] ) ) ) )
```

Syntax:

- The verb "loves" lacks its object: it makes a verb phrase with a trace
  (VP-TRACE) by itself.
- The VP-TRACE and its subject "John" make a sentence with a trace
  (S-TRACE).
- The comma attaches to it, making another S-TRACE.
- The topic "Mary" and this S-TRACE make the sentence (the schema is
  `filler_head`).

Semantics:

- arg2 (the loved) of "loves" is the topic "Mary", c1.

### Imperatives

> Pass me the salt.

```
(S-IMP
    (VX
        (VX Pass[pred=verb_arg123, tense=untensed, arg1=unk, arg2=c3, arg3=c4] )
        (NP[id=c3] me ) )
    (NP[id=c4] (DP the[pred=det_arg1, arg1=c6] ) (NX[id=c6] salt ) ) )
```

Syntax:

- The verb "Pass" and its indirect object "me" make a verb (VX).
- This VX and its direct object "the salt" make the imperative sentence
  (S-IMP).
- The imperative verb is untensed.

Semantics:

- arg1 (the giver) of "Pass" is unknown.

### Inversion

> Hardly does anyone like John.

```
(S-INV
    (ADVP Hardly[pred=adj_arg1, arg1=c2] )
    (S-INV[id=c2, head=c3, sem_head=c7]
        (VX[id=c3]
            (VX does[pred=aux_arg12, arg1=c5, arg2=c7] )
            (NP[id=c5] (NX anyone ) ) )
        (VP[id=c7]
            (VX like[pred=verb_arg12, arg1=c5, arg2=c9] )
            (NP[id=c9] (NX John ) ) ) ) )
```

Syntax:

- "does anyone" is a verb (VX), not a usual constituent.
- "does anyone" and the verb phrase "like John" make the inverted
  sentence (S-INV).
- The adverb "Hardly" and the inverted sentence make another inverted
  sentence.

Semantics:

- arg1 of "Hardly" is the inverted sentence "does anyone like John", c2.

### Quotation

> "I love you," John says.

```
(S
    (PN "[pred=punct_arg1, arg1=c2] )
    (S[id=c2]
        (S[id=c3]
            (NP[id=c4] I )
            (VP
                (VX love[pred=verb_arg12, arg1=c4, arg2=c7] )
                (NP[id=c7] you ) ) )
        (S-TRACE
            (PN ,[pred=punct_arg1, arg1=c10] )
            (S-TRACE[id=c10]
                (PN "[pred=punct_arg1, arg1=c12] )
                (S-TRACE[id=c12]
                    (NP[id=c13] (NX John ) )
                    (VP-TRACE says[pred=verb_arg12, arg1=c13, arg2=c3] ) ) ) ) ) )
```

Syntax:

- The verb "says" lacks its complement: "John says" is a sentence with a
  trace (S-TRACE).
- The quotation "I love you" (S) and the S-TRACE (with the comma and the
  closing quotation mark attached to it) make a sentence; the opening
  quotation mark attaches to the whole.

Semantics:

- arg2 (what is said) of "says" is the quotation "I love you", c3.
- The quotation marks and the comma (`punct_arg1`) have the phrases they
  attach to as arg1.

(The tree differs from the one in the Enju 2 manual, where the quotation
marks enclosed the quotation; the predicate-argument relations are the
same.)

### Titles in quotation marks

> Mary's "My Love Story" is published.

```
(S
    (NP[id=c1]
        (DP
            (NP[id=c3] (NX Mary ) )
            (DX 's[pred=poss_arg12, arg1=c6, arg2=c3] ) )
        (NX[id=c6]
            (NX[head=c8, sem_head=c9]
                (NX[id=c8] "[pred=quote_arg23, arg2=c9, arg3=c14] )
                (NP[id=c9]
                    (DP My[pred=det_arg1, arg1=c11] )
                    (NX[id=c11]
                        (NP Love[pred=noun_arg1, arg1=c13] )
                        (NX[id=c13] Story ) ) ) )
            (PN[id=c14] " ) ) )
    (VP[head=c16, sem_head=c17]
        (VX[id=c16] is[pred=aux_arg12, arg1=c1, arg2=c17] )
        (VP[id=c17] published[pred=verb_arg12, arg1=unk, arg2=c1] ) ) )
```

Syntax:

- The opening quotation mark and "My Love Story" make a nominal (NX) whose
  syntactic head is the quotation mark (c8) and semantic head is "My Love
  Story" (c9); the closing quotation mark (PN) attaches to it.
- The possessive "Mary's" and the title make the noun phrase.

Semantics:

- The opening quotation mark has the predicate type `quote_arg23`: its
  arg2 is the content "My Love Story", c9, and its arg3 is the closing
  quotation mark, c14.

### Tough constructions

> Mary is easy to please.

```
(S
    (NP[id=c1] (NX Mary ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c5] )
        (ADJP[id=c5]
            (ADJX easy[pred=adj_arg12, arg1=c1, arg2=c7] )
            (CP-TRACE[id=c7, head=c8, sem_head=c9]
                (CX[id=c8] to[pred=comp_arg1, arg1=c9] )
                (VP-TRACE[id=c9] please[pred=verb_arg12, arg1=unk, arg2=c1] ) ) ) ) )
```

Syntax:

- The verb "please" lacks its object: it makes a verb phrase with a trace
  (VP-TRACE) by itself.
- "to" and this verb phrase make the infinitive with a trace (CP-TRACE).
- The adjective "easy" (ADJX) and the CP-TRACE make the adjective phrase
  "easy to please".

Semantics:

- The adjective has the predicate type `adj_arg12`: its arg1 is "Mary",
  c1, and its arg2 is the infinitive "to please", c7.
- arg2 of "please" is the subject "Mary", c1, and its arg1 is unknown.

## 14. Punctuation

### Sentence-final punctuation

> John loves Mary.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VX loves[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5] (NX Mary ) ) ) )
```

The sentence-final period (and "?" and "!") is not given to the parser: it
has no `tok`.  In the XML format, it is left as text outside the tags (see
the example in [section 1](#1-introduction)).

### Punctuation inside a sentence

A comma or other punctuation that is not a conjunction is a PN with the
predicate type `punct_arg1`, and attaches to a neighboring phrase, its arg1:
see [Sentence-initial adverbs](#sentence-initial-adverbs) and
[Subordinating conjunctions](#subordinating-conjunctions-the-subordinate-clause-first).
For commas as conjunctions see [Connectives](#11-connectives); for
parentheses, see [Apposition and parentheses](#apposition-and-parentheses).

## 15. Time expressions and numbers

### Time adverbials without prepositions

> Now John loves Mary.

```
(S
    (ADVP Now[pred=adj_arg1, arg1=c2] )
    (S[id=c2]
        (NP[id=c3] (NX John ) )
        (VP
            (VX loves[pred=verb_arg12, arg1=c3, arg2=c7] )
            (NP[id=c7] (NX Mary ) ) ) ) )
```

Syntax:

- The adverb "Now" (ADVP) and the sentence "John loves Mary" make another
  sentence.

Semantics:

- arg1 of "Now" is the sentence "John loves Mary", c2.

### Time adverbials with prepositions

> John dumps Mary in June.

```
(S
    (NP[id=c1] (NX John ) )
    (VP
        (VP[id=c4]
            (VX dumps[pred=verb_arg12, arg1=c1, arg2=c6] )
            (NP[id=c6] (NX Mary ) ) )
        (PP
            (PX in[pred=prep_arg12, arg1=c4, arg2=c10] )
            (NP[id=c10] (NX June ) ) ) ) )
```

Syntax:

- The preposition "in" and the noun "June" make the prepositional phrase
  "in June" (PP), which modifies the verb phrase "dumps Mary".

Semantics:

- arg1 of "in" is the verb phrase "dumps Mary", c4, and arg2 is "June", c10.

### Numbers before nouns

> Toyota gains 2 percent.

```
(S
    (NP[id=c1] (NX Toyota ) )
    (VP
        (VX gains[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5]
            (NX (ADJP 2[pred=adj_arg1, arg1=c8] ) (NX[id=c8] percent ) ) ) ) )
```

Syntax:

- The number "2" is ADJP.
- The number and the noun "percent" make the nominal "2 percent".

Semantics:

- arg1 of the number is the noun, c8.

### Numbers without a noun

> One is enough.

```
(S
    (NP[id=c1] (NX One[pred=noun_arg0] ) )
    (VP
        (VX is[pred=verb_arg12, arg1=c1, arg2=c5] )
        (ADJP[id=c5] enough[pred=adj_arg1, arg1=c1] ) ) )
```

Syntax:

- The number "One", with no noun after it, is a nominal (NX) and makes a
  noun phrase.

Semantics:

- "One" has the predicate type `noun_arg0`, as a noun.

### Symbols

> Toyota gains 2 %.

```
(S
    (NP[id=c1] (NX Toyota ) )
    (VP
        (VX gains[pred=verb_arg12, arg1=c1, arg2=c5] )
        (NP[id=c5]
            (NX (ADJP 2[pred=adj_arg1, arg1=c8] ) (NX[id=c8] % ) ) ) ) )
```

Syntax:

- The percent sign is the head noun of the object (NX).
- The number "2" modifies it.

## 16. Converting the XML output into the bracketed notation

The bracketed notation of this document is made from the XML output in
this way:

1. For each `cons`, write `(` and its `cat`.  If its `xcat` is not empty,
   add `-` and the values of `xcat`, joined by `-`.
2. In brackets after it, write `id=` and its `id` if some argument (or
   `head` or `sem_head`) refers to it, and `head=...` and `sem_head=...` if
   they are different.
3. For a `cons` with a `tok` in it, write the word, and in brackets after
   it `pred=`, the `pred` and the arguments (`mod`, `arg1`, ...) of the
   `tok`, if it has arguments.  Otherwise, write its daughters.
4. Write `)`.

The following Python script does this (`python3 brackets.py < output.xml`
for the output of `enju parse -xml`):

```python
import sys
import xml.etree.ElementTree as ET

ARGS = ["mod", "arg1", "arg2", "arg3", "arg4"]

def label(c, refs):
    a = c.attrib
    s = "-".join([a["cat"]] + a.get("xcat", "").split())
    attrs = []
    if a["id"] in refs:
        attrs.append("id=" + a["id"])
    if a["head"] != a["sem_head"]:
        attrs += ["head=" + a["head"], "sem_head=" + a["sem_head"]]
    return s + ("[" + ", ".join(attrs) + "]" if attrs else "")

def word(t):
    args = [f"{k}={t.attrib[k]}" for k in ARGS if k in t.attrib]
    if not args:
        return t.text
    return t.text + "[" + ", ".join(["pred=" + t.attrib["pred"]] + args) + "]"

def brackets(c, refs):
    kids = list(c)
    if kids[0].tag == "tok":
        inside = word(kids[0])
    else:
        inside = " ".join(brackets(k, refs) for k in kids)
    return "(" + label(c, refs) + " " + inside + " )"

for line in sys.stdin:
    sentence = ET.fromstring(line)
    refs = set()
    for e in sentence.iter():
        refs.update(e.attrib[k] for k in ARGS if k in e.attrib)
        if e.tag == "cons" and e.attrib["head"] != e.attrib["sem_head"]:
            refs.update([e.attrib["head"], e.attrib["sem_head"]])
    for tree in sentence.findall("cons"):
        print(brackets(tree, refs))
```

It writes each tree on one line; in this document, the trees are
indented for readability.
