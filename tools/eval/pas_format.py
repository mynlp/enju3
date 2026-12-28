"""Reading the files of the evaluation (tokens, predicate-argument
structures: see eval_pas.py), and precision, recall and F."""


def blocks(path):
    """The lines of each sentence of a file with a blank line after each sentence."""
    out = [[]]
    for line in open(path, encoding="utf-8"):
        line = line.rstrip("\n")
        if line:
            out[-1].append(line)
        else:
            out.append([])
    if not out[-1]:
        out.pop()
    return out


def labeled_deps(pas, word=lambda w: w):
    """The dependencies of the predicate-argument lines of a sentence:
    (predicate word, predicate type, label, argument word), the words given
    by `word` of their indices; unknown arguments left out."""
    out = set()
    for w, line in enumerate(pas):
        pred, *args = line.split("\t")
        for a in args:
            label, arg = a.split("=")
            if arg != "unk":
                out.add((word(w), pred, label, word(int(arg))))
    return out


def prf(correct, system, gold):
    """Precision, recall and F (in percent) of `correct` of `system` items
    against `gold` items."""
    p, r = correct / system if system else 0, correct / gold if gold else 0
    return 100 * p, 100 * r, 200 * p * r / (p + r) if p + r else 0
