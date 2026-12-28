//! The feature structure workspace with the English grammar's types.

use std::sync::Arc;

use tfs_core::{Atom, Handle, Store, Unifier, Workspace, WsError};
use tfs_text::workspace::{
    WorkspaceError, node_from_desc, node_to_string, overwrite_desc, unify_path_desc,
};
use tfs_text::{format_path, fs_to_string, load_type_system, parse_fs, parse_path};

struct W {
    ws: Workspace,
}

impl W {
    fn new() -> W {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../grammars/english/types.tfs"
        );
        let src = std::fs::read_to_string(path).unwrap();
        let ts = Arc::new(load_type_system(&src).unwrap_or_else(|e| panic!("{e}")));
        W {
            ws: Workspace::new(ts),
        }
    }

    fn fs(&mut self, src: &str) -> Handle {
        self.fs_with(src, &[])
    }

    fn fs_with(&mut self, src: &str, vars: &[(&str, Handle)]) -> Handle {
        node_from_desc(&mut self.ws, src, vars)
            .unwrap_or_else(|e| panic!("{src}: {e}"))
            .unwrap_or_else(|| panic!("{src}: inconsistent"))
    }

    fn path(&self, p: &str) -> Vec<tfs_core::Step> {
        parse_path(self.ws.type_system(), p).unwrap()
    }

    fn get(&mut self, h: Handle, p: &str) -> Handle {
        let path = self.path(p);
        self.ws.get(h, &path).unwrap().unwrap()
    }

    fn unify_path(&mut self, h: Handle, p: &str, desc: &str) -> bool {
        let path = self.path(p);
        unify_path_desc(&mut self.ws, h, &path, desc, &[]).unwrap()
    }

    fn show(&mut self, h: Handle) -> String {
        node_to_string(&mut self.ws, h).unwrap()
    }

    fn type_name(&self, h: Handle) -> String {
        let t = self.ws.type_of(h).unwrap();
        self.ws.type_system().type_name(t).to_string()
    }

    fn ty(&self, name: &str) -> tfs_core::TypeId {
        self.ws.type_system().type_id(name).unwrap()
    }
}

const CAT: &str = r"SYNSEM\LOCAL\CAT";

#[test]
fn unify_and_paths() {
    let mut w = W::new();
    let a = w.fs(r"SYNSEM\LOCAL\CAT\(HEAD\hpsg_verb & VAL\SUBJ\none)");
    assert_eq!(w.type_name(a), "hpsg_sign");
    let b = w.fs(r"SYNSEM\LOCAL\CAT\HEAD\VFORM\hpsg_fin");
    assert!(w.ws.unify(a, b).unwrap());
    // Both handles denote the unified node.
    assert!(w.ws.identical(a, b).unwrap());
    let head = w.get(a, &format!(r"{CAT}\HEAD"));
    assert_eq!(w.type_name(head), "hpsg_verb");
    let vform = w.get(b, &format!(r"{CAT}\HEAD\VFORM"));
    assert_eq!(w.type_name(vform), "hpsg_fin");
    let subj = w.get(a, &format!(r"{CAT}\VAL\SUBJ"));
    assert_eq!(w.type_name(subj), "none");
    // A path expands nodes with their appropriate types.
    let inv = w.get(a, &format!(r"{CAT}\HEAD\INV"));
    assert_eq!(w.type_name(inv), "hpsg_binary");
    // A feature that cannot be appropriate.
    let path = w.path(&format!(r"{CAT}\HEAD\CASE"));
    assert_eq!(w.ws.get(a, &path), Ok(None));
    assert_eq!(w.type_name(head), "hpsg_verb");
    // lookup does not expand.
    let path = w.path(r"SYNSEM\NONLOCAL\INHER");
    assert_eq!(w.ws.lookup(a, &path), Ok(None));
    let path = w.path(&format!(r"{CAT}\HEAD\VFORM"));
    let v = w.ws.lookup(a, &path).unwrap().unwrap();
    assert!(w.ws.identical(v, vform).unwrap());
}

#[test]
fn failure_leaves_the_state_unchanged() {
    let mut w = W::new();
    let a = w.fs(r"SYNSEM\LOCAL\CAT\(HEAD\$H & VAL\COMPS\[LOCAL\CAT\HEAD\$H])");
    let before = w.show(a);
    let n = w.ws.num_handles();
    // Fails deep inside, after partial unification of HEAD.
    let b = w.fs(
        r"SYNSEM\LOCAL\CAT\(HEAD\(hpsg_verb & VFORM\hpsg_fin) & VAL\COMPS\[LOCAL\CAT\HEAD\hpsg_noun])",
    );
    assert!(!w.ws.unifiable(a, b).unwrap());
    assert!(!w.ws.unify(a, b).unwrap());
    assert_eq!(w.show(a), before);
    assert!(!w.unify_path(
        a,
        &format!(r"{CAT}\HEAD"),
        "hpsg_noun & CASE\\hpsg_nom & VFORM\\hpsg_fin"
    ));
    assert_eq!(w.show(a), before);
    assert_eq!(w.ws.num_handles(), n + 1);
    // unifiable does not change anything either.
    let c = w.fs(r"SYNSEM\LOCAL\CAT\HEAD\hpsg_noun");
    assert!(w.ws.unifiable(a, c).unwrap());
    assert_eq!(w.show(a), before);
    assert!(w.ws.unify(a, c).unwrap());
    assert_eq!(
        w.show(a),
        r"hpsg_sign & SYNSEM\(hpsg_synsem & LOCAL\(hpsg_local & CAT\(hpsg_cat & HEAD\($1 & hpsg_noun) & VAL\(hpsg_valence & COMPS\[hpsg_synsem & LOCAL\(hpsg_local & CAT\(hpsg_cat & HEAD\$1))]))))"
    );
}

#[test]
fn explain_unification_failures() {
    let mut w = W::new();
    let a = w.fs(r"SYNSEM\LOCAL\CAT\(HEAD\$H & VAL\COMPS\[bot, LOCAL\CAT\HEAD\$H])");
    let before = w.show(a);
    // The clash is met through the sharing; the shortest path is reported.
    let b = w.fs(r"SYNSEM\LOCAL\CAT\(HEAD\hpsg_verb & VAL\COMPS\[bot, LOCAL\CAT\HEAD\hpsg_noun])");
    let clashes = w.ws.explain_unify(b, a).unwrap();
    assert_eq!(clashes.len(), 1);
    let (root, path) = clashes[0].at.clone().unwrap();
    assert_eq!(root, 0);
    assert_eq!(
        format_path(w.ws.type_system(), &path),
        format!(r"{CAT}\HEAD")
    );
    let mut values = [clashes[0].left.as_str(), clashes[0].right.as_str()];
    values.sort();
    assert_eq!(values, ["hpsg_noun", "hpsg_verb"]);
    assert_eq!(w.show(a), before);
    // A list position, and lists of different lengths.
    let c = w.fs(r"SYNSEM\LOCAL\CAT\VAL\COMPS\[bot, LOCAL\CAT\HEAD\hpsg_noun]");
    let v = w.fs(r"SYNSEM\LOCAL\CAT\VAL\COMPS\[bot, LOCAL\CAT\HEAD\hpsg_verb]");
    let clashes = w.ws.explain_unify(c, v).unwrap();
    let (_, path) = clashes[0].at.clone().unwrap();
    assert_eq!(
        format_path(w.ws.type_system(), &path),
        format!(r"{CAT}\VAL\COMPS[1]\LOCAL\CAT\HEAD")
    );
    let d = w.fs(r"SYNSEM\LOCAL\CAT\VAL\COMPS\[bot]");
    let clashes = w.ws.explain_unify(a, d).unwrap();
    let (root, path) = clashes[0].at.clone().unwrap();
    assert_eq!(
        (root, format_path(w.ws.type_system(), &path)),
        (0, format!(r"{CAT}\VAL\COMPS"))
    );
    let mut values = [clashes[0].left.as_str(), clashes[0].right.as_str()];
    values.sort();
    assert_eq!(values, ["[]", "nonempty list"]);
    // Unifiable: no failures.
    let e = w.fs(r"SYNSEM\LOCAL\CAT\HEAD\hpsg_noun");
    assert!(w.ws.explain_unify(a, e).unwrap().is_empty());
    assert_eq!(w.show(a), before);
}

#[test]
fn undo_to_marks() {
    let mut w = W::new();
    let a = w.fs("hpsg_sign");
    let m1 = w.ws.mark();
    assert!(w.unify_path(a, &format!(r"{CAT}\HEAD"), "hpsg_verbal"));
    let s1 = w.show(a);
    let m2 = w.ws.mark();
    assert!(w.unify_path(a, &format!(r"{CAT}\HEAD"), "hpsg_nominal"));
    let x = w.get(a, &format!(r"{CAT}\HEAD"));
    assert_eq!(w.type_name(x), "hpsg_gerund");
    let path = w.path(r"SYNSEM\LOCAL\CAT\HEAD\CASE");
    assert!(w.ws.restrict(a, &path).unwrap());
    let m3 = w.ws.mark();
    w.ws.undo(m2).unwrap();
    assert_eq!(w.show(a), s1);
    // Handles and marks made after m2 are gone.
    assert_eq!(w.ws.type_of(x), Err(WsError::InvalidHandle(x)));
    assert_eq!(w.ws.undo(m3), Err(WsError::InvalidMark(m3)));
    // m2 can be used again.
    assert!(w.unify_path(a, &format!(r"{CAT}\HEAD"), "hpsg_verb"));
    w.ws.undo(m2).unwrap();
    assert_eq!(w.show(a), s1);
    w.ws.undo(m1).unwrap();
    assert_eq!(w.show(a), "hpsg_sign");
    // A released mark keeps the state.
    let m = w.ws.mark();
    assert!(w.unify_path(a, &format!(r"{CAT}\HEAD"), "hpsg_noun"));
    w.ws.release(m).unwrap();
    assert_eq!(w.ws.undo(m), Err(WsError::InvalidMark(m)));
    assert_eq!(
        w.show(a),
        r"hpsg_sign & SYNSEM\(hpsg_synsem & LOCAL\(hpsg_local & CAT\(hpsg_cat & HEAD\hpsg_noun)))"
    );
}

#[test]
fn sharing_between_handles() {
    let mut w = W::new();
    // An auxiliary's SUBJ is its complement's.
    let aux = w.fs(r"SYNSEM\LOCAL\CAT\VAL\(SUBJ\$S & COMPS\[LOCAL\CAT\VAL\SUBJ\$S])");
    let vp = w.fs(r"SYNSEM\LOCAL\CAT\HEAD\hpsg_verb");
    let comp = w.get(aux, &format!(r"{CAT}\VAL\COMPS[0]"));
    let vp_synsem = w.get(vp, "SYNSEM");
    assert!(w.ws.unify(comp, vp_synsem).unwrap());
    // Constraining the VP's subject constrains the auxiliary's.
    assert!(w.unify_path(
        vp,
        &format!(r"{CAT}\VAL\SUBJ"),
        r"ELEM\LOCAL\CAT\HEAD\hpsg_noun"
    ));
    let s1 = w.get(aux, &format!(r"{CAT}\VAL\SUBJ\ELEM\LOCAL\CAT\HEAD"));
    let s2 = w.get(vp, &format!(r"{CAT}\VAL\SUBJ\ELEM\LOCAL\CAT\HEAD"));
    assert!(w.ws.identical(s1, s2).unwrap());
    assert_eq!(w.type_name(s1), "hpsg_noun");
    let subj = w.get(aux, &format!(r"{CAT}\VAL\SUBJ"));
    assert_eq!(w.type_name(subj), "synsem_some");
}

#[test]
fn lists() {
    let mut w = W::new();
    let a = w.fs(
        r"SYNSEM\LOCAL\CAT\VAL\(COMPS\[hpsg_synsem & LOCAL\CAT\HEAD\hpsg_noun | $T] & CONJ\$T)",
    );
    let comps = w.get(a, &format!(r"{CAT}\VAL\COMPS"));
    let (items, tail) = w.ws.list_items(comps).unwrap().unwrap();
    assert_eq!(items.len(), 1);
    let tail = tail.unwrap();
    assert_eq!(w.type_name(tail), "list");
    // COMPS[1] extends the open tail, which is CONJ.
    let second = w.get(a, &format!(r"{CAT}\VAL\COMPS[1]"));
    assert_eq!(w.type_name(second), "hpsg_synsem_base");
    let conj0 = w.get(a, &format!(r"{CAT}\VAL\CONJ[0]"));
    assert!(w.ws.identical(second, conj0).unwrap());
    let head = w.get(a, &format!(r"{CAT}\VAL\COMPS[0]\LOCAL\CAT\HEAD"));
    assert_eq!(w.type_name(head), "hpsg_noun");
    // Closing the list.
    assert!(w.unify_path(a, &format!(r"{CAT}\VAL\CONJ"), "[_]"));
    let (items, tail) = w.ws.list_items(comps).unwrap().unwrap();
    assert_eq!((items.len(), tail), (2, None));
    assert!(!w.unify_path(a, &format!(r"{CAT}\VAL\COMPS"), "[]"));
    assert!(!w.unify_path(a, &format!(r"{CAT}\VAL\COMPS"), "[_, _, _]"));
    assert!(w.unify_path(a, &format!(r"{CAT}\VAL\COMPS"), "[_, _]"));
    let path = w.path(&format!(r"{CAT}\VAL\COMPS[2]"));
    assert_eq!(w.ws.get(a, &path), Ok(None));
    // An empty list.
    let e = w.fs(r"SYNSEM\LOCAL\CAT\VAL\COMPS\[]");
    let comps = w.get(e, &format!(r"{CAT}\VAL\COMPS"));
    assert_eq!(w.ws.list_items(comps).unwrap(), Some((vec![], None)));
    // List elements must satisfy the element type.
    let bad = node_from_desc(&mut w.ws, r"SYNSEM\LOCAL\CAT\VAL\COMPS\[hpsg_noun]", &[]);
    assert_eq!(bad, Ok(None));
}

#[test]
fn optional_values() {
    let mut w = W::new();
    let x = w.fs(r"LOCAL\CAT\HEAD\hpsg_noun");
    let a = w.fs_with(
        r"SYNSEM\LOCAL\CAT\VAL\(SUBJ\(some & ELEM\$X) & SPEC\none)",
        &[("X", x)],
    );
    let subj = w.get(a, &format!(r"{CAT}\VAL\SUBJ"));
    assert_eq!(w.type_name(subj), "synsem_some");
    let elem = w.get(a, &format!(r"{CAT}\VAL\SUBJ\ELEM"));
    assert!(w.ws.identical(elem, x).unwrap());
    // The element type narrowed the bound node.
    assert_eq!(w.type_name(x), "hpsg_synsem");
    assert!(!w.unify_path(a, &format!(r"{CAT}\VAL\SUBJ"), "none"));
    assert!(!w.unify_path(a, &format!(r"{CAT}\VAL\SPEC\ELEM"), "bot"));
    let spec = w.get(a, &format!(r"{CAT}\VAL\SPEC"));
    assert_eq!(w.type_name(spec), "none");
    // SUBJ\ELEM on an unconstrained sign makes SUBJ some.
    let b = w.fs("hpsg_sign");
    let e = w.get(b, &format!(r"{CAT}\VAL\SUBJ\ELEM"));
    assert_eq!(w.type_name(e), "hpsg_synsem_base");
    let s = w.get(b, &format!(r"{CAT}\VAL\SUBJ"));
    assert_eq!(w.type_name(s), "synsem_some");
}

#[test]
fn descriptions_with_variables() {
    let mut w = W::new();
    let filler = w.fs(r"CAT\HEAD\hpsg_noun");
    // A trace's LOCAL is its filler's.
    let trace = w.fs_with(
        r#"PHON\[] & SYNSEM\(LOCAL\$F & NONLOCAL\INHER\SLASH\ELEM\$F)"#,
        &[("$F", filler)],
    );
    let local = w.get(trace, r"SYNSEM\LOCAL");
    assert!(w.ws.identical(local, filler).unwrap());
    assert_eq!(w.type_name(filler), "hpsg_local");
    // Binding a node to an inconsistent description is a failure, not an
    // error, and changes nothing.
    let before = w.show(filler);
    let r = node_from_desc(
        &mut w.ws,
        r"SYNSEM\LOCAL\($F & CAT\HEAD\hpsg_verb)",
        &[("F", filler)],
    );
    assert_eq!(r, Ok(None));
    assert_eq!(w.show(filler), before);
    // Bad descriptions are errors.
    assert!(matches!(
        node_from_desc(&mut w.ws, r"SYNSEM\NOFEAT\a", &[]),
        Err(WorkspaceError::FsPtr(_))
    ));
    assert!(matches!(
        node_from_desc(&mut w.ws, r"no_such_type", &[]),
        Err(WorkspaceError::FsPtr(_))
    ));
    assert!(matches!(
        node_from_desc(&mut w.ws, r"SYNSEM\(", &[]),
        Err(WorkspaceError::FsPtr(_))
    ));
    assert!(matches!(
        node_from_desc(&mut w.ws, "$X", &[("X", Handle::from_bits(9999))]),
        Err(WorkspaceError::Workspace(WsError::InvalidHandle(_)))
    ));
}

#[test]
fn overwrite_restrict_generalize() {
    let mut w = W::new();
    let comp = w.fs(r"LOCAL\CAT\HEAD\hpsg_noun");
    let a = w.fs_with(
        r"SYNSEM\LOCAL\CAT\(HEAD\(hpsg_verb & VFORM\hpsg_fin & AUX\hpsg_aux_minus) & VAL\(COMPS\[$C] & SUBJ\none))",
        &[("C", comp)],
    );
    let other = w.fs_with(r"SYNSEM\$C", &[("C", comp)]);
    // overwrite: only a's value changes; other keeps the old one.
    let path = w.path(r"SYNSEM\LOCAL\CAT\VAL\COMPS");
    assert!(overwrite_desc(&mut w.ws, a, &path, "[]", &[]).unwrap());
    let comps = w.get(a, &format!(r"{CAT}\VAL\COMPS"));
    assert_eq!(w.ws.list_items(comps).unwrap(), Some((vec![], None)));
    let o = w.get(other, "SYNSEM");
    assert!(w.ws.identical(o, comp).unwrap());
    // The value must satisfy the feature's constraint.
    let path = w.path(r"SYNSEM\LOCAL\CAT\VAL\SUBJ");
    let before = w.show(a);
    assert!(!overwrite_desc(&mut w.ws, a, &path, "hpsg_noun", &[]).unwrap());
    assert_eq!(w.show(a), before);
    assert!(overwrite_desc(&mut w.ws, a, &path, r"ELEM\$C", &[("C", comp)]).unwrap());
    let e = w.get(a, &format!(r"{CAT}\VAL\SUBJ\ELEM"));
    assert!(w.ws.identical(e, comp).unwrap());
    // overwrite with a handle.
    let fin = w.ws.new_node(w.ty("hpsg_fin_pres"));
    let path = w.path(r"SYNSEM\LOCAL\CAT\HEAD\VFORM");
    assert!(w.ws.overwrite(a, &path, fin).unwrap());
    let v = w.get(a, &format!(r"{CAT}\HEAD\VFORM"));
    assert!(w.ws.identical(v, fin).unwrap());
    // restrict: back to the appropriate type.
    let path = w.path(r"SYNSEM\LOCAL\CAT\HEAD\VFORM");
    assert!(w.ws.restrict(a, &path).unwrap());
    let v = w.get(a, &format!(r"{CAT}\HEAD\VFORM"));
    assert_eq!(w.type_name(v), "hpsg_vform");
    assert!(!w.ws.identical(v, fin).unwrap());
    // restrict of a path that is not there changes nothing.
    let b = w.fs("hpsg_sign");
    let path = w.path(r"SYNSEM\LOCAL\CAT\HEAD");
    assert!(w.ws.restrict(b, &path).unwrap());
    assert_eq!(w.show(b), "hpsg_sign");
    // generalize: verb -> verbal (as a lexical rule turns a verb into a
    // gerund), keeping the features of hpsg_verbal shared with the old value.
    let shared_head = w.fs("hpsg_sign");
    let head = w.get(a, &format!(r"{CAT}\HEAD"));
    let path = w.path(r"SYNSEM\LOCAL\CAT\HEAD");
    assert!(w.ws.unify_path(shared_head, &path, head).unwrap());
    let old_aux = w.get(a, &format!(r"{CAT}\HEAD\AUX"));
    assert!(w.ws.generalize(a, &path, w.ty("hpsg_verbal")).unwrap());
    let new_head = w.get(a, &format!(r"{CAT}\HEAD"));
    assert_eq!(w.type_name(new_head), "hpsg_verbal");
    let new_aux = w.get(a, &format!(r"{CAT}\HEAD\AUX"));
    assert!(w.ws.identical(new_aux, old_aux).unwrap());
    assert!(w.unify_path(a, &format!(r"{CAT}\HEAD"), "hpsg_gerund"));
    // The other sign keeps the verb.
    let h2 = w.get(shared_head, &format!(r"{CAT}\HEAD"));
    assert_eq!(w.type_name(h2), "hpsg_verb");
    assert_eq!(w.type_name(new_head), "hpsg_gerund");
    // Paths must end in a feature.
    let path = w.path(r"SYNSEM\LOCAL\CAT\VAL\COMPS[0]");
    assert_eq!(w.ws.restrict(a, &path), Err(WsError::NotFeaturePath));
    // Everything is undone by undo.
    let m = w.ws.mark();
    let s = w.show(a);
    let path = w.path(r"SYNSEM\LOCAL");
    assert!(w.ws.restrict(a, &path).unwrap());
    assert_eq!(w.show(a), "hpsg_sign");
    w.ws.undo(m).unwrap();
    assert_eq!(w.show(a), s);
}

#[test]
fn copy_identical_equivalent() {
    let mut w = W::new();
    let x = w.fs(r"LOCAL\CAT\HEAD\hpsg_noun");
    let a = w.fs_with(
        r"SYNSEM\(LOCAL\CAT\VAL\(SUBJ\ELEM\$X & COMPS\[$Y, $Y]) & NONLOCAL\INHER\SLASH\none)",
        &[("X", x)],
    );
    let c = w.ws.copy(a).unwrap();
    assert!(!w.ws.identical(a, c).unwrap());
    assert!(w.ws.equivalent(a, c).unwrap());
    assert_eq!(w.show(a), w.show(c));
    // Sharing with the rest is cut: x is not in the copy.
    let cx = w.get(c, &format!(r"{CAT}\VAL\SUBJ\ELEM"));
    assert!(!w.ws.identical(cx, x).unwrap());
    assert!(w.unify_path(x, r"LOCAL\CAT\HEAD\CASE", "hpsg_nom"));
    assert!(!w.ws.equivalent(a, c).unwrap());
    // Internal sharing is kept.
    let y0 = w.get(c, &format!(r"{CAT}\VAL\COMPS[0]"));
    let y1 = w.get(c, &format!(r"{CAT}\VAL\COMPS[1]"));
    assert!(w.ws.identical(y0, y1).unwrap());
    // Sharing matters for equivalence.
    let p = w.fs(r"SYNSEM\LOCAL\CAT\VAL\COMPS\[$Y, $Y]");
    let q = w.fs(r"SYNSEM\LOCAL\CAT\VAL\COMPS\[_, _]");
    let r = w.fs(r"SYNSEM\LOCAL\CAT\VAL\COMPS\[hpsg_synsem_base, hpsg_synsem_base]");
    assert!(!w.ws.equivalent(p, q).unwrap());
    assert!(w.ws.equivalent(q, r).unwrap());
    // Expanding by a path does not change equivalence.
    let s1 = w.fs("hpsg_sign");
    let s2 = w.fs("hpsg_sign");
    w.get(s2, &format!(r"{CAT}\HEAD\MOD"));
    assert!(w.ws.equivalent(s1, s2).unwrap());
    assert!(!w.ws.identical(s1, s2).unwrap());
    let s3 = w.fs(r"SYNSEM\LOCAL\CAT\HEAD\hpsg_head");
    assert!(w.ws.equivalent(s1, s3).unwrap());
    let s3 = w.fs(r"SYNSEM\LOCAL\CAT\HEAD\hpsg_verb");
    assert!(!w.ws.equivalent(s1, s3).unwrap());
    let s4 = w.fs(r"SYNSEM\LOCAL\CAT\VAL\COMPS\list(hpsg_synsem_base)");
    assert!(w.ws.equivalent(s1, s4).unwrap());
    let s5 = w.fs(r"SYNSEM\LOCAL\CAT\VAL\COMPS\[]");
    assert!(!w.ws.equivalent(s1, s5).unwrap());
}

#[test]
fn values_and_printing() {
    let mut w = W::new();
    let a = w.fs(r#"PHON\["dog", 3, 1.5] & SYNSEM\LOCAL\CAT\HEAD\hpsg_noun"#);
    let s = w.get(a, "PHON[0]");
    let i = w.get(a, "PHON[1]");
    let f = w.get(a, "PHON[2]");
    assert_eq!(w.ws.atom(s).unwrap(), Some(Atom::String("dog")));
    assert_eq!(w.ws.atom(i).unwrap(), Some(Atom::Int(3)));
    assert_eq!(w.ws.atom(f).unwrap(), Some(Atom::Float(1.5)));
    assert_eq!(w.ws.atom(a).unwrap(), None);
    assert_eq!(w.type_name(s), "string");
    assert_eq!(w.type_name(i), "integer");
    let dog = w.ws.new_string("dog");
    assert!(w.ws.unifiable(s, dog).unwrap());
    let cat = w.ws.new_string("cat");
    assert!(!w.ws.unifiable(s, cat).unwrap());
    let head = w.get(a, &format!(r"{CAT}\HEAD"));
    let t = w.ws.type_of(head).unwrap();
    assert!(w.ws.type_system().subsumes(w.ty("hpsg_nominal"), t));
    assert_eq!(
        w.show(a),
        r#"hpsg_sign & PHON\["dog", 3, 1.5] & SYNSEM\(hpsg_synsem & LOCAL\(hpsg_local & CAT\(hpsg_cat & HEAD\hpsg_noun)))"#
    );
    // The printed form reads back as an equivalent structure.
    let printed = w.show(a);
    let b = w.fs(&printed);
    assert!(w.ws.equivalent(a, b).unwrap());
}

#[test]
fn import_and_export() {
    let mut w = W::new();
    let mut store = Store::new(w.ws.type_system().clone());
    let mut u = Unifier::new();
    let src = r#"SYNSEM\LOCAL\CAT\(HEAD\$H & VAL\(SUBJ\(some & ELEM\LOCAL\CAT\HEAD\$H) & COMPS\[] )) & PHON\["walks"]"#;
    let fs = parse_fs(&mut store, &mut u, src).unwrap();
    let h = w.ws.import(&store, fs).unwrap();
    assert_eq!(w.show(h), fs_to_string(&store, fs));
    let heads = (
        w.get(h, &format!(r"{CAT}\HEAD")),
        w.get(h, &format!(r"{CAT}\VAL\SUBJ\ELEM\LOCAL\CAT\HEAD")),
    );
    assert!(w.ws.identical(heads.0, heads.1).unwrap());
    // Changes in the workspace do not touch the store.
    assert!(w.unify_path(h, &format!(r"{CAT}\HEAD"), "hpsg_verb"));
    let mut other = Store::new(w.ws.type_system().clone());
    let out = w.ws.export(h, &mut other).unwrap();
    assert_eq!(fs_to_string(&other, out), w.show(h));
    let before = fs_to_string(&store, fs);
    assert!(!before.contains("hpsg_verb"));
    // A type system loaded again is the same one.
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../grammars/english/types.tfs"
    );
    let ts2 = Arc::new(load_type_system(&std::fs::read_to_string(path).unwrap()).unwrap());
    let mut s2 = Store::new(ts2);
    assert!(w.ws.export(h, &mut s2).is_ok());
    let small = Arc::new(load_type_system("a <- [bot].").unwrap());
    let mut s3 = Store::new(small);
    assert_eq!(w.ws.export(h, &mut s3), Err(WsError::OtherTypeSystem));
}

#[test]
fn many_operations_are_not_quadratic() {
    // A chain of signs sharing their heads, built and undone repeatedly.
    let mut w = W::new();
    let start = std::time::Instant::now();
    let root = w.fs(r"SYNSEM\LOCAL\CAT\HEAD\hpsg_noun");
    let shown = w.show(root);
    for round in 0..20 {
        let m = w.ws.mark();
        let mut prev = root;
        for _ in 0..500 {
            let next = w.fs("hpsg_sign");
            let h = w.get(prev, &format!(r"{CAT}\HEAD"));
            let path = w.path(&format!(r"{CAT}\HEAD"));
            assert!(w.ws.unify_path(next, &path, h).unwrap());
            assert!(!w.unify_path(next, &format!(r"{CAT}\HEAD"), "hpsg_verb"));
            prev = next;
        }
        assert!(w.unify_path(root, &format!(r"{CAT}\HEAD\CASE"), "hpsg_nom"));
        let last = w.get(prev, &format!(r"{CAT}\HEAD\CASE"));
        assert_eq!(w.type_name(last), "hpsg_nom", "round {round}");
        w.ws.undo(m).unwrap();
        w.ws.release(m).unwrap();
    }
    assert_eq!(w.show(root), shown);
    assert!(start.elapsed().as_secs() < 10);
}
