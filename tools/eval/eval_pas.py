"""Precision and recall of predicate-argument dependencies.

Usage: python eval_pas.py GOLD_TOKENS GOLD_PAS SYS_TOKENS SYS_PAS [--sys-text FILE]

TOKENS: one word per line `surface<TAB>base<TAB>pos...` (only the surface
form is used), a blank line after each sentence.  PAS: one word per line `pred(<TAB>label=arg)*`
(arg: a word index or `unk`), a blank line after each sentence; an empty
sentence has no analysis (see so_to_input.py and the semantics example).

A dependency is (predicate word, predicate type, label, argument word); the
unlabeled one is (predicate word, argument word).  Words are identified by
their character spans in the sentence without spaces; when the two sides'
texts differ (the treebank conversion changes a few tokens), the gold
characters are mapped to the system's by aligning the texts.  Sentences
without gold analyses are not evaluated.  Without --sys-text the sentences
correspond one to one; with it (the system's input text, one sentence per
line, e.g. another parser's input), each gold sentence is matched to the most similar
of the next few system sentences.
"""
import difflib
import sys

from pas_format import blocks, labeled_deps, prf


def chars(tokens):
    """The words without spaces, and the span of each word in it."""
    text, out = "", []
    for line in tokens:
        w = line.split("\t")[0]
        out.append((len(text), len(text) + len(w)))
        text += w
    return text, out


def deps(sp, pas):
    """The labeled and unlabeled dependencies of a sentence, the words
    identified by their spans `sp`."""
    labeled = labeled_deps(pas, lambda w: sp[w])
    unlabeled = {(p, a) for p, _, _, a in labeled}
    return labeled, unlabeled


def alignment(src, dst):
    """The position in dst of each character of src that the two have in
    common (as difflib aligns them)."""
    m = difflib.SequenceMatcher(None, src, dst, autojunk=False)
    pos = {}
    for x, y, n in m.get_matching_blocks():
        for k in range(n):
            pos[x + k] = y + k
    return pos


def remap(pos, a, b):
    """The span aligned (by `alignment`) to src[a:b], or None if it is not
    kept."""
    if a in pos and b - 1 in pos and pos[b - 1] - pos[a] == b - 1 - a:
        return (pos[a], pos[b - 1] + 1)
    return None


def main():
    gold_tokens, gold_pas, sys_tokens, sys_pas = sys.argv[1:5]
    sys_text = sys.argv[sys.argv.index("--sys-text") + 1] if "--sys-text" in sys.argv else None
    gt, gp, st, sp = blocks(gold_tokens), blocks(gold_pas), blocks(sys_tokens), blocks(sys_pas)
    assert len(gt) == len(gp) and len(st) == len(sp)
    if sys_text:
        lines = [l.replace(" ", "") for l in open(sys_text, encoding="utf-8").read().split("\n")]
        pairs, j = [], 0
        for i, toks in enumerate(gt):
            text = chars(toks)[0]

            def similarity(k):
                # the part of the gold text found in the line, then the similarity of the two
                # (a short gold text may lack much of its line, e.g. `True` of `True ! !`)
                m = difflib.SequenceMatcher(None, text, lines[k][: len(text) + 5], autojunk=False)
                return sum(b.size for b in m.get_matching_blocks()) / max(len(text), 1), m.ratio()

            k = max(range(j, min(j + 10, len(lines))), key=similarity)
            assert similarity(k)[0] > 0.8, f"no system sentence for gold sentence {i}"
            pairs.append((i, k))
            j = k + 1
    else:
        assert len(gt) == len(st)
        pairs = [(i, i) for i in range(len(gt))]

    counts = {"labeled": [0, 0, 0], "unlabeled": [0, 0, 0]}  # correct, system, gold
    sentences = parsed = exact = 0
    for i, j in pairs:
        if not gp[i]:
            continue
        sentences += 1
        gtext, gspans = chars(gt[i])
        stext, sspans = chars(st[j])
        if gtext != stext:
            # words not in the system's text never match (but still count)
            pos = alignment(gtext, stext)
            gspans = [remap(pos, a, b) or ("unaligned", k) for k, (a, b) in enumerate(gspans)]
        g = deps(gspans, gp[i])
        s = deps(sspans, sp[j]) if sp[j] else (set(), set())
        parsed += bool(sp[j])
        exact += g[0] == s[0]
        for kind, gd, sd in (("labeled", g[0], s[0]), ("unlabeled", g[1], s[1])):
            c = counts[kind]
            c[0] += len(gd & sd)
            c[1] += len(sd)
            c[2] += len(gd)
    print(f"sentences: {sentences} evaluated, {parsed} with output, {exact} exactly right")
    for kind, (c, s, g) in counts.items():
        p, r, f = prf(c, s, g)
        print(f"{kind:9}  P {p:.2f}  R {r:.2f}  F {f:.2f}  ({c} / {s} / {g})")


if __name__ == "__main__":
    main()
