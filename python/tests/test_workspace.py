"""The feature structure workspace of enju_parser with the English grammar.

Run with `uv run --with pytest pytest tests/test_workspace.py`.
"""

from pathlib import Path

import enju_parser

GRAMMAR = Path(__file__).resolve().parents[2] / "grammars/english/grammar.toml"
TEMPLATES = GRAMMAR.parent / "testdata/templates.tfs"  # those of the test data
CAT = r"SYNSEM\LOCAL\CAT"

_grammar = None


def workspace():
    global _grammar
    if _grammar is None:
        _grammar = enju_parser.Grammar(str(GRAMMAR), templates=str(TEMPLATES))
    return enju_parser.Workspace(_grammar)


def raises(f, *args, error=ValueError):
    try:
        f(*args)
    except error:
        return True
    return False


def test_unify_undo_and_sharing():
    ws = workspace()
    s = ws.fs(CAT + r"\(HEAD\hpsg_verb & VAL\SUBJ\none)")
    assert s.type == "hpsg_sign" and s.workspace is ws
    head = s.get(CAT + r"\HEAD")
    assert head.type == "hpsg_verb"
    m = ws.mark()
    t = ws.fs(CAT + r"\HEAD\VFORM\hpsg_fin")
    assert s != t and s.unify(t)
    assert s == t and s.handle != t.handle  # the same node, two handles
    assert ws.node(t.handle) == s
    assert s.get(CAT + r"\HEAD\VFORM").type == "hpsg_fin"
    before = str(s)
    # A failure changes nothing.
    assert not s.unify_path(CAT + r"\VAL\SUBJ", r"ELEM\bot")
    assert not s.unifiable(CAT + r"\HEAD\hpsg_noun")
    assert str(s) == before
    ws.undo(m)
    assert s != head and s.lookup(CAT + r"\HEAD\VFORM") is None
    assert raises(lambda: t.type)  # made after the mark
    u = ws.new("bot")  # in the slot of t: t stays invalid
    assert raises(lambda: t.type) and raises(lambda: t == u) and u.type == "bot"
    # A description sharing with existing nodes (a trace's LOCAL).
    filler = ws.fs(r"CAT\HEAD\hpsg_noun")
    trace = ws.fs(r"SYNSEM\(LOCAL\$F & NONLOCAL\INHER\SLASH\(some & ELEM\$F))", {"F": filler})
    assert trace.get(r"SYNSEM\NONLOCAL\INHER\SLASH\ELEM") == filler
    assert trace.get(r"SYNSEM\NONLOCAL\INHER\SLASH").is_subtype("some")
    # Not hashable; not equal to other objects.
    assert raises(hash, s, error=TypeError) and s != s.handle
    # Feature structures of another workspace.
    other = workspace().new("bot")
    assert other != s and raises(s.unify, other) and raises(s.unify_path, "", other)
    assert raises(ws.fs, r"SYNSEM\$F", {"F": other}) and raises(ws.node, 12345)


def test_lists_and_values():
    ws = workspace()
    s = ws.fs(r'PHON\["dog", 3] & ' + CAT + r"\VAL\COMPS\[LOCAL\CAT\HEAD\hpsg_noun | $T]")
    assert s.get("PHON[0]").value == "dog"
    assert s.get("PHON[1]").value == 3
    assert s.value is None
    elems, tail = s.get(CAT + r"\VAL\COMPS").list_items()
    assert len(elems) == 1 and tail is not None
    assert s.get(CAT + r"\VAL\COMPS[0]\LOCAL\CAT\HEAD").type == "hpsg_noun"
    assert s.unify_path(CAT + r"\VAL\COMPS", "[_, _]")
    elems, tail = s.get(CAT + r"\VAL\COMPS").list_items()
    assert len(elems) == 2 and tail is None
    assert s.get(CAT + r"\VAL\COMPS[2]") is None
    assert s.list_items() is None


def test_non_monotonic_operations_and_copy():
    ws = workspace()
    comp = ws.fs(r"LOCAL\CAT\HEAD\hpsg_noun")
    s = ws.fs(CAT + r"\(HEAD\(hpsg_verb & AUX\hpsg_aux_minus) & VAL\COMPS\[$C])", {"C": comp})
    other = ws.fs(r"SYNSEM\$C", {"C": comp})
    m = ws.mark()
    assert s.overwrite(CAT + r"\VAL\COMPS", "[]")
    assert s.get(CAT + r"\VAL\COMPS").list_items() == ([], None)
    assert other.get("SYNSEM") == comp
    aux = s.get(CAT + r"\HEAD\AUX")
    assert s.generalize(CAT + r"\HEAD", "hpsg_verbal")
    assert s.get(CAT + r"\HEAD").type == "hpsg_verbal"
    assert s.get(CAT + r"\HEAD\AUX") == aux
    assert s.restrict(CAT + r"\HEAD")
    assert s.get(CAT + r"\HEAD").type == "hpsg_head"
    ws.undo(m)
    assert s.get(CAT + r"\HEAD").type == "hpsg_verb"
    assert s.overwrite(CAT + r"\VAL\COMPS", ws.fs("[]"))
    ws.undo(m)
    c = s.copy()
    assert s.equivalent(c) and s != c
    assert c.get(CAT + r"\VAL\COMPS[0]") != comp
    # Templates of the grammar.
    name = _grammar.template_names()[0]
    t = ws.template(name)
    assert t.equivalent(t.copy())
    # Errors.
    assert raises(ws.fs, r"SYNSEM\NO_SUCH_FEATURE\bot")
    assert raises(ws.fs, CAT + r"\HEAD\CASE\hpsg_nom & " + CAT + r"\HEAD\hpsg_verb")
    assert raises(s.get, "NO_SUCH_FEATURE")
    assert raises(ws.new, "no_such_type")
    assert raises(s.restrict, CAT + r"\VAL\COMPS[0]")
    assert raises(s.generalize, CAT + r"\HEAD", "no_such_type")
    assert raises(ws.undo, 12345)
    assert raises(ws.template, "no such template")


INVERSE = Path(__file__).resolve().parents[2] / "crates/hpsg-parser/tests/data/inverse_rules.tfs"
LEXICAL = (
    r"PHON\[{s}] & LEX_SPEC\(lex_entry & LEX_TEMPLATE\{t}"
    r" & LEX_WORD\(word & SURFACE\{s} & POSITION\{i}))"
)


def leaf(ws, h, template, surface, i):
    """Unifies a leaf with a template and the word (as the parser does)."""
    q = lambda x: '"' + x + '"'
    lex = LEXICAL.format(s=q(surface), t=q(template), i=i)
    return h.unify(ws.template(template)) and h.unify_path("", lex)


def test_rules_top_down():
    # (subj_head_schema (empty_spec_head_schema "[D<N.3sg>]")
    #                   "[NP.nom<VP.bse>]-singular3rd_verb_rule") for "John runs"
    ws = workspace()
    root = ws.new("bot")
    assert ws.apply_root(root)
    left, right = ws.new("bot"), ws.new("bot")
    assert ws.apply_rule("subj_head_schema", root, [left, right])
    assert [r for r, _ in ws.suspended()] == ["subj_head_schema"] * 2  # QUE, PHON
    d = ws.new("bot")
    assert ws.apply_rule("empty_spec_head_schema", left, [d])
    # A wrong template fails.
    before = str(root)
    assert not right.unify(ws.template("[D<N.3sg>]"))
    assert str(root) == before
    assert leaf(ws, d, "[D<N.3sg>]", "John", 0)
    assert leaf(ws, right, "[NP.nom<VP.bse>]-singular3rd_verb_rule", "runs", 1)
    assert ws.resume() and ws.suspended() == []
    assert ws.is_root(root)
    items, tail = root.get("PHON").list_items()
    assert [x.value for x in items] == ["John", "runs"] and tail is None
    assert root.get(r"DTRS\NONHEAD_DTR\DTRS\HEAD_DTR") == d
    # Failures and errors.
    x = ws.new("bot")
    before = str(root)
    assert not ws.apply_rule("head_comp_schema", root, [left, x])
    assert str(root) == before
    # Why: the left daughter (a saturated NP) has no complement for x.
    assert ws.explain_rule("head_comp_schema", root, [left, x]) == [
        (0, CAT + r"\VAL\COMPS", "nonempty list", "[]")]
    assert str(root) == before
    assert ws.explain_rule("subj_head_schema", ws.new("bot"), [ws.new("bot"), ws.new("bot")]) == []
    y = ws.fs(CAT + r"\VAL\SUBJ\synsem_some")
    assert ws.explain_root(y) == [(0, CAT + r"\VAL\SUBJ", "none", "synsem_some")]
    assert y.explain_unify(ws.fs(CAT + r"\VAL\SUBJ\none")) == [
        (0, CAT + r"\VAL\SUBJ", "synsem_some", "none")]
    assert raises(ws.apply_rule, "no_such_schema", root, [left])
    assert raises(ws.apply_rule, "subj_head_schema", root, [left])


def test_rules_of_a_separate_file():
    ws = workspace()
    inv = ws.load_rules(str(INVERSE))
    assert inv.rule_names() == ["subj_head_schema", "identity"] and inv.has_root()
    assert inv.rule_names(arity=2) == ["subj_head_schema"] and inv.rule_names(arity=1) == ["identity"]
    root = ws.new("bot")
    assert ws.apply_root(root, rules=inv)
    left, right = ws.new("bot"), ws.new("bot")
    vform = CAT + r"\HEAD\VFORM"
    m = ws.mark()
    assert ws.apply_rule("subj_head_schema", root, [left, right], rules=inv, nth=1)
    assert root.get(vform).type == "hpsg_base"
    ws.undo(m)
    assert not ws.apply_rule("subj_head_schema", root, [left, right], rules=inv, nth=2)
    assert ws.apply_rule("subj_head_schema", root, [left, right], rules=inv)
    assert root.get(vform).type == "hpsg_fin"
    d = ws.new("bot")
    assert ws.apply_rule("empty_spec_head_schema", left, [d])  # the grammar's
    assert leaf(ws, d, "[D<N.3sg>]", "John", 0)
    assert leaf(ws, right, "[NP.nom<VP.bse>]-singular3rd_verb_rule", "runs", 1)
    assert ws.resume() and ws.suspended() == []
    assert ws.is_root(root, rules=inv) and not ws.is_root(d, rules=inv)
    assert raises(ws.parse_rules, "root($S) := $S = @no_such_macro.")
    assert raises(ws.load_rules, "/no/such/file.tfs")



def test_type_system():
    ts = enju_parser.TypeSystem(str(GRAMMAR.parent / "types.tfs"))
    assert "hpsg_verb" in ts and "no_such_type" not in ts and len(ts) == len(ts.types())
    assert ts.is_subtype("hpsg_verb", "hpsg_head") and not ts.is_subtype("hpsg_head", "hpsg_verb")
    assert "hpsg_verbal" in ts.parents("hpsg_verb") and "hpsg_verb" in ts.children("hpsg_verbal")
    assert ts.subtypes("hpsg_verbal")[0] == "hpsg_verbal" and "hpsg_verb" in ts.subtypes("hpsg_verbal")
    assert ts.glb("hpsg_verb", "hpsg_noun") is None and ts.glb("hpsg_verb", "hpsg_head") == "hpsg_verb"
    assert ts.features("hpsg_synsem")[0] == ("LOCAL", "hpsg_local")
    assert ts.introducer("LOCAL") == "hpsg_synsem"
    assert raises(ts.parents, "no_such_type")
    # a workspace over the type system alone: no templates or rules
    ws = enju_parser.Workspace(ts)
    s = ws.fs(CAT + r"\HEAD\hpsg_verb")
    assert s.get(CAT + r"\HEAD").type == "hpsg_verb"
    assert raises(ws.template, "[D<N.3sg>]") and raises(ws.apply_root, s)
    assert workspace().type_system.types() == ts.types()


def test_features():
    ws = workspace()
    s = ws.fs(CAT + r"\HEAD\hpsg_verb")
    names = [f for f, _ in s.features()]
    assert names[:2] == ["PHON", "SYNSEM"]
    synsem = dict(s.features())["SYNSEM"]
    assert synsem == s.get("SYNSEM")
    assert ws.new("bot").features() == []


def test_attempt():
    ws = workspace()
    s = ws.fs(CAT + r"\HEAD\hpsg_verb")
    head = CAT + r"\HEAD"
    before = str(s)
    with ws.attempt() as a:  # kept
        assert s.unify_path(head + r"\VFORM", "hpsg_fin")
    assert not a.failed and str(s) != before
    before = str(s)
    with ws.attempt() as a:  # failed: undone
        assert s.unify_path(head + r"\INV", "hpsg_plus")
        a.fail()
    assert a.failed and str(s) == before
    try:
        with ws.attempt():  # an exception: undone, and raised
            s.unify_path(head + r"\INV", "hpsg_plus")
            raise KeyError
    except KeyError:
        pass
    assert str(s) == before
    with ws.attempt():  # nested
        with ws.attempt() as inner:
            s.unify_path(head + r"\INV", "hpsg_plus")
            inner.fail()
        assert str(s) == before


if __name__ == "__main__":
    for name, f in list(globals().items()):
        if name.startswith("test_"):
            f()
            print("ok", name)
