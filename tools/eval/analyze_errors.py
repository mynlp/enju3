"""Where do the errors of predicate-argument dependencies come from?

Usage: python analyze_errors.py GOLD_TOKENS GOLD_PAS GOLD_TREES SYS_TREES SYS_PAS FORESTS

All on the same words (the parser run on the gold tokens).  GOLD_TREES and
SYS_TREES: derivations, one per line (`-` for none); FORESTS: the forests of
`enju make-forests` (the supertagger's candidates of each word, and whether
the gold derivation is in each forest), the SYS_TREES' (`enju decode-forest`).
Run in enju3's Python environment (it reads FORESTS with torch).

Reports
  - dependencies of sentences whose gold derivation is / is not in the forest;
  - the chosen lexical entries: accuracy, and whether the gold entry was a
    candidate;
  - missed gold dependencies by cause: a wrong lexical entry of the
    predicate or of the argument word, or neither (structure);
  - F by predicate type and argument label.
"""
import json
import re
import sys
from collections import Counter, defaultdict

from pas_format import blocks, labeled_deps as deps, prf

LEAF = re.compile(r'"((?:[^"\\]|\\.)*)"')


def leaves(tree):
    return None if tree == "-" else [json.loads(f'"{m}"') for m in LEAF.findall(tree)]


def kind(pred):
    """noun_arg1 -> noun"""
    return pred.split("_arg")[0].split("_mod")[0]


def main():
    gtok, gpas, gtrees, strees, spas, forests = sys.argv[1:7]
    gp, sp = blocks(gpas), blocks(spas)
    gt = [l.rstrip("\n") for l in open(gtrees)]
    st = [l.rstrip("\n") for l in open(strees)]
    import torch
    data = torch.load(forests, map_location="cpu", weights_only=False)["forests"]
    cand = [[set(c) for c in f["candidates"]] for f in data]
    in_forest = [f.get("gold") is not None for f in data]
    n = len(gp)
    assert len(sp) == len(gt) == len(st) == len(cand) == len(in_forest) == n

    group = defaultdict(lambda: [0, 0, 0, 0])  # correct, system, gold, sentences exact
    words = wrong_entries = 0
    gold_in_cands = Counter()
    causes = Counter()
    by_type = defaultdict(lambda: [0, 0, 0])
    for i in range(n):
        if not gp[i]:
            continue  # no gold analysis
        g = deps(gp[i])
        s = deps(sp[i]) if sp[i] else set()
        key = "gold derivation in the forest" if in_forest[i] else "gold derivation NOT in the forest"
        c = group[key]
        c[0] += len(g & s); c[1] += len(s); c[2] += len(g); c[3] += g == s
        gl, sl = leaves(gt[i]), leaves(st[i])
        if sl is not None and gl is not None:
            right = [a == b for a, b in zip(gl, sl)]
            words += len(right)
            wrong_entries += right.count(False)
            for w, ok in enumerate(right):
                if not ok:
                    gold_in_cands["wrong entry; gold entry was a candidate" if gl[w] in cand[i][w]
                                  else "wrong entry; gold entry NOT a candidate"] += 1
        else:
            right = None
        for d in g - s:
            w, _, _, a = d
            if right is None:
                causes["no parse"] += 1
            elif not right[w] and not right[a]:
                causes["predicate and argument entries wrong"] += 1
            elif not right[w]:
                causes["predicate entry wrong"] += 1
            elif not right[a]:
                causes["argument entry wrong"] += 1
            else:
                causes["entries right (structure)"] += 1
        for d in g:
            by_type[(kind(d[1]), d[2])][2] += 1
        for d in s:
            by_type[(kind(d[1]), d[2])][1] += 1
        for d in g & s:
            by_type[(kind(d[1]), d[2])][0] += 1

    print("Dependencies by whether the gold derivation is in the forest (labeled):")
    tot = [0, 0, 0, 0]
    for key, (c, s, g, e) in sorted(group.items()):
        sents = sum(1 for i in range(n) if gp[i] and (in_forest[i] == (key.startswith("gold derivation in"))))
        p, r, f = prf(c, s, g)
        print(f"  {key:35} {sents:5} sentences  P {p:.2f} R {r:.2f} F {f:.2f}  exact {e}")
        tot = [a + b for a, b in zip(tot, (c, s, g, e))]
    print(f"  {'all':35} {'':5}            F {prf(*tot[:3])[2]:.2f}  exact {tot[3]}")

    print(f"\nChosen lexical entries: {words - wrong_entries}/{words} right "
          f"({100 * (words - wrong_entries) / words:.2f}%)")
    for k, v in gold_in_cands.most_common():
        print(f"  {k}: {v}")

    missed = sum(causes.values())
    print(f"\nMissed gold dependencies ({missed}) by cause:")
    for k, v in causes.most_common():
        print(f"  {k:40} {v:5}  {100 * v / missed:.1f}%")

    print("\nBy predicate type and label (gold count >= 200), sorted by errors:")
    rows = []
    for (t, l), (c, s, g) in by_type.items():
        if g >= 200:
            rows.append((g - c + s - c, t, l, *prf(c, s, g), g))
    for err, t, l, p, r, f, g in sorted(rows, reverse=True):
        print(f"  {t:10} {l:5}  gold {g:5}  P {p:.2f} R {r:.2f} F {f:.2f}  errors {err}")


if __name__ == "__main__":
    main()
