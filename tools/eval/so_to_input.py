"""Read the parser's stand-off output (`enju parse --format so`) as parser
input, derivations and predicate-argument structures.

Usage: python so_to_input.py TEXT SO TOKENS TREES [PAS]

TEXT is the parser's input (one sentence per line) and SO its stand-off
output.  Writes
  TOKENS: one token per line `surface<TAB>base<TAB>pos<TAB>start<TAB>end`, a
          blank line after each sentence (the words parsed, with their base
          forms, and their byte offsets in the sentence's line of TEXT);
  TREES:  one line per sentence: the derivation in the tree syntax of
          hpsg_parser::Tree (rule names with `_schema`, templates quoted),
          or `-` if the sentence has no parse;
  PAS:    the predicate-argument structures, one line per token
          `pred<TAB>label=arg...` (arg: the index of the argument's semantic
          head word in the sentence, or `unk`), a blank line after each
          sentence (read by pas_format.py).
"""
import html
import re
import sys

ATTR = re.compile(r'(\w+)="([^"]*)"')


def read_so(path):
    sentences = []
    for line in open(path, encoding="utf-8"):
        line = line.rstrip("\n")
        if not line:
            continue
        start, end, rest = line.split("\t", 2)
        kind, _, attrs = rest.partition(" ")
        node = {"start": int(start), "end": int(end), "kind": kind}
        node.update((k, html.unescape(v)) for k, v in ATTR.findall(attrs))
        if kind == "sentence":
            sentences.append({"node": node, "nodes": []})
        else:
            sentences[-1]["nodes"].append(node)
    return sentences


def quote(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def build(nodes, i):
    """Tree text for nodes[i] and the index after its subtree."""
    n = nodes[i]
    if n["kind"] == "tok":
        return quote(n["lexentry"]), i + 1
    schema = n.get("schema", "")
    if not schema:  # the phrase over a single word
        assert nodes[i + 1]["kind"] == "tok", n
        return build(nodes, i + 1)
    kids, j = [], i + 1
    while True:
        k, j = build(nodes, j)
        kids.append(k)
        if j >= len(nodes) or nodes[j]["start"] >= n["end"] or nodes[j - 1]["end"] >= n["end"]:
            break
    return f"({schema}_schema {' '.join(kids)})", j


# The attributes of a token that are arguments: mod, arg1, arg2, ...
ARG_LABEL = re.compile(r"mod|arg\d+")


def arg_labels(token):
    """The argument labels of a token, mod first, then arg1, arg2, ..."""
    labels = [k for k in token if ARG_LABEL.fullmatch(k)]
    return sorted(labels, key=lambda k: (k != "mod", int(k[3:]) if k != "mod" else 0))


def pas_lines(nodes):
    """The predicate-argument structure of each token."""
    by_id = {n["id"]: n for n in nodes if "id" in n}
    toks = [n for n in nodes if n["kind"] == "tok"]
    index = {n["id"]: i for i, n in enumerate(toks)}

    def head_word(node_id):
        while node_id not in index:
            node_id = by_id[node_id]["sem_head"]
        return index[node_id]

    lines = []
    for t in toks:
        fields = [t.get("pred", "-")]
        for label in arg_labels(t):
            v = t[label]
            fields.append(f"{label}={'unk' if v == 'unk' else head_word(v)}")
        lines.append("\t".join(fields))
    return lines


def main():
    text_path, so_path, tokens_path, trees_path = sys.argv[1:5]
    pas_out = open(sys.argv[5], "w", encoding="utf-8") if len(sys.argv) > 5 else None
    text = open(text_path, "rb").read()  # the offsets are in bytes
    with open(tokens_path, "w", encoding="utf-8") as tok_out, open(trees_path, "w", encoding="utf-8") as tree_out:
        for s in read_so(so_path):
            nodes = s["nodes"]
            begin = s["node"]["start"]
            for n in nodes:
                if n["kind"] == "tok":
                    surface = text[n["start"]:n["end"]].decode()
                    start, end = n["start"] - begin, n["end"] - begin
                    tok_out.write(f"{surface}\t{n['base']}\t{n['pos']}\t{start}\t{end}\n")
            tok_out.write("\n")
            ok = s["node"].get("parse_status") == "success" and nodes and nodes[0]["kind"] == "cons"
            tree_out.write((build(nodes, 0)[0] if ok else "-") + "\n")
            if pas_out:
                pas_out.write("".join(line + "\n" for line in pas_lines(nodes)) + "\n")


if __name__ == "__main__":
    main()
