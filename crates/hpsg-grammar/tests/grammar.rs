//! Grammar files: macros, disjunctive goals, append, phases and errors.

use std::sync::Arc;

use hpsg_grammar::{EvalError, Grammar, GrammarError, Phase};
use tfs_core::{FsPtr, Restrictor, Store, Unifier};
use tfs_text::{fs_to_string, load_type_system, parse_fs};

const TYPES: &str = r"
    opt <- [bot].  none <- [opt].  some <- [opt] + [ELEM\bot].
    cat <- [bot].  n <- [cat].  v <- [cat].  s <- [cat].
    dtrs <- [bot] + [L\bot, R\bot].
    sign <- [bot] + [CAT\cat, SLASH\opt, PHON\list, DTRS\dtrs].
";

const GRAMMAR: &str = r#"
    % At most one of the daughters has a non-empty SLASH; the mother gets it.
    @slash_union := [none, none, none] ; [none, $S & some, $S] ; [$S & some, none, $S].
    @phrase := sign & DTRS\dtrs.

    binary_rule(comb, $L, $R, $M) :=
        $L = CAT\n & SLASH\$LS & PHON\$LP,
        $R = CAT\v & SLASH\$RS & PHON\$RP,
        $M = @phrase & CAT\s & SLASH\$S & PHON\$P & DTRS\(L\$L & R\$R),
        [$LS, $RS, $S] = @slash_union,
        append($LP, $RP, $P).

    % Two uses of one macro do not share its variables.
    binary_rule(twice, $L, $R, $M) :=
        $L = CAT\n & SLASH\$A,
        $R = CAT\n & SLASH\$B,
        $M = CAT\n & SLASH\$C,
        [$A, none, $X] = @slash_union,
        [$B, none, $Y] = @slash_union,
        [$X, $Y, $C] = @slash_union.

    % A disjunction written in place, sharing a variable with the rest.
    unary_rule(either, $D, $M) :=
        $D = CAT\$C & SLASH\none,
        $C = (n ; v),
        $M = CAT\s & SLASH\(some & ELEM\$C).

    root($Sign) := $Sign = CAT\s & SLASH\none.
"#;

struct Env {
    store: Store,
    u: Unifier,
    grammar: Grammar,
}

impl Env {
    fn new() -> Self {
        Self::with(GRAMMAR).unwrap()
    }

    fn with(src: &str) -> Result<Self, GrammarError> {
        let ts = Arc::new(load_type_system(TYPES).unwrap());
        let mut store = Store::new(ts.clone());
        let mut u = Unifier::new();
        let restrictor = Restrictor::new(
            &ts,
            &[ts.feat_id("PHON").unwrap(), ts.feat_id("DTRS").unwrap()],
        );
        let grammar = Grammar::load(&mut store, &mut u, src, &restrictor)?;
        Ok(Env { store, u, grammar })
    }

    fn fs(&mut self, src: &str) -> FsPtr {
        parse_fs(&mut self.store, &mut self.u, src).unwrap()
    }

    fn apply(&mut self, rule: &str, phase: Phase, dtrs: &[&str]) -> Result<Vec<String>, EvalError> {
        let dtrs: Vec<FsPtr> = dtrs.iter().map(|d| self.fs(d)).collect();
        let rule = self.grammar.rule(rule).unwrap().clone();
        let mothers = self
            .grammar
            .apply(&mut self.u, &mut self.store, &rule, phase, &dtrs)?;
        let mut out: Vec<String> = mothers
            .iter()
            .map(|&m| fs_to_string(&self.store, m))
            .collect();
        out.sort();
        Ok(out)
    }
}

#[test]
fn disjunction_selects_alternatives() {
    let mut env = Env::new();
    let l = r#"sign & CAT\n & SLASH\none & PHON\["a"]"#;
    let r = r#"sign & CAT\v & SLASH\(some & ELEM\n) & PHON\["b"]"#;
    let m = env.apply("comb", Phase::Full, &[l, r]).unwrap();
    assert_eq!(m.len(), 1);
    // The mother's SLASH is the right daughter's, and its PHON shares the
    // right daughter's PHON as tail.
    assert_eq!(
        m[0],
        r#"sign & CAT\s & SLASH\($1 & some & ELEM\n) & PHON\[$2 & "a" | $3 & ["b"]] & DTRS\(dtrs & L\(sign & CAT\n & SLASH\none & PHON\[$2]) & R\(sign & CAT\v & SLASH\$1 & PHON\$3))"#
    );

    // Both SLASH values non-empty: no alternative applies.
    let r2 = r#"sign & CAT\v & SLASH\some & PHON\["b"]"#;
    let l2 = r#"sign & CAT\n & SLASH\some & PHON\["a"]"#;
    assert_eq!(
        env.apply("comb", Phase::Full, &[l2, r2]).unwrap(),
        Vec::<String>::new()
    );

    // Unknown SLASH values: every alternative is a solution.
    let l3 = r#"sign & CAT\n & PHON\["a"]"#;
    let r3 = r#"sign & CAT\v & PHON\["b"]"#;
    assert_eq!(env.apply("comb", Phase::Full, &[l3, r3]).unwrap().len(), 3);
}

#[test]
fn parse_phase_drops_restricted_goals() {
    let mut env = Env::new();
    // PHON and DTRS are restricted: no PHON in the mother, and append is not
    // evaluated (it would fail on these open lists in the full phase).
    let l = r"sign & CAT\n & SLASH\none";
    let r = r"sign & CAT\v & SLASH\none";
    let m = env.apply("comb", Phase::Parse, &[l, r]).unwrap();
    assert_eq!(m, vec![r"sign & CAT\s & SLASH\none".to_string()]);
    assert_eq!(
        env.apply("comb", Phase::Full, &[l, r]),
        Err(EvalError::AppendUninstantiated {
            rule: "comb".into()
        })
    );
}

#[test]
fn macro_variables_are_local_to_each_use() {
    let mut env = Env::new();
    let some_n = r"CAT\n & SLASH\(some & ELEM\n)";
    let none = r"CAT\n & SLASH\none";
    assert_eq!(
        env.apply("twice", Phase::Full, &[some_n, none]).unwrap(),
        vec![r"sign & CAT\n & SLASH\(some & ELEM\n)"]
    );
    assert_eq!(
        env.apply("twice", Phase::Full, &[none, none]).unwrap(),
        vec![r"sign & CAT\n & SLASH\none"]
    );
    assert!(
        env.apply("twice", Phase::Full, &[some_n, some_n])
            .unwrap()
            .is_empty()
    );
}

#[test]
fn inline_disjunction_with_shared_variable() {
    let mut env = Env::new();
    let m = env
        .apply("either", Phase::Full, &[r"CAT\v & SLASH\none"])
        .unwrap();
    assert_eq!(m, vec![r"sign & CAT\s & SLASH\(some & ELEM\v)"]);
    let m = env
        .apply("either", Phase::Full, &[r"CAT\cat & SLASH\none"])
        .unwrap();
    assert_eq!(
        m,
        vec![
            r"sign & CAT\s & SLASH\(some & ELEM\n)",
            r"sign & CAT\s & SLASH\(some & ELEM\v)"
        ]
    );
    assert!(
        env.apply("either", Phase::Full, &[r"CAT\s & SLASH\none"])
            .unwrap()
            .is_empty()
    );
}

#[test]
fn root_condition() {
    let mut env = Env::new();
    for (sign, ok) in [
        (r"CAT\s & SLASH\none", true),
        (r"CAT\s & SLASH\some", false),
        (r"CAT\n", false),
    ] {
        let fs = env.fs(sign);
        let g = env.grammar.clone();
        assert_eq!(
            g.is_root(&mut env.u, &mut env.store, Phase::Parse, fs),
            Ok(ok),
            "{sign}"
        );
    }
}

#[test]
fn append_splits_a_known_list() {
    let src = r"binary_rule(split, $A, $B, $M) := $M = [$X, $Y], append($A, $B, [$X, $Y]).";
    let mut env = Env::with(&format!("{GRAMMAR}\n{src}")).unwrap();
    let m = env
        .apply("split", Phase::Full, &[r"list", r"list"])
        .unwrap();
    assert_eq!(m.len(), 3, "[] + [x, y], [x] + [y], [x, y] + []: {m:?}");
}

#[test]
fn errors() {
    let err = |src: &str| {
        Env::with(src)
            .err()
            .unwrap_or_else(|| panic!("no error for {src}"))
    };
    assert!(
        err("foo($X) := $X = sign.")
            .message
            .contains("unknown declaration")
    );
    assert!(
        err("unary_rule(r, $D, $M) := $M = @nosuch.")
            .message
            .contains("unknown macro")
    );
    assert!(
        err("@a := @b. @b := @a. root($S) := $S = @a.")
            .message
            .contains("refers to itself")
    );
    assert!(
        err("root($S) := $S = n, $S = v.")
            .message
            .contains("inconsistent")
    );
    assert!(
        err("root($S) := $S = (n ; v), $S = s.")
            .message
            .contains("no alternative")
    );
    // 3^7 alternatives on each side: too many pairs
    let side = |v: &str| format!("[{}]", vec![format!("(n ; v ; ${v})"); 7].join(", "));
    assert!(
        err(&format!("root($S) := {} = {}.", side("X"), side("Y")))
            .message
            .contains("too many alternatives")
    );
    assert!(
        err("root($S) := foo($S).")
            .message
            .contains("unknown relation")
    );
    assert!(
        err("unary_rule(r, $D) := $D = n.")
            .message
            .contains("expected")
    );
    let e = err("root($S) := $S = n.\nroot($T) := $T = v.");
    assert_eq!((e.line, e.message.as_str()), (2, "root is declared twice"));
}

#[test]
fn rules_in_a_workspace() {
    use tfs_core::{TypeId, Workspace};
    use tfs_text::workspace::{node_from_desc, node_to_string};
    let env = Env::new();
    let (store, g) = (&env.store, &env.grammar);
    let mut ws = Workspace::new(store.type_system().clone());
    let m = ws.new_node(TypeId::BOT);
    assert!(g.ws_apply_root(store, &mut ws, m, 0).unwrap());
    let (l, r) = (ws.new_node(TypeId::BOT), ws.new_node(TypeId::BOT));
    let before = node_to_string(&mut ws, m).unwrap();
    // The root's SLASH none leaves one alternative of @slash_union.
    assert!(
        !g.ws_apply_rule(store, &mut ws, "comb", m, &[l, r], 1)
            .unwrap()
    );
    assert_eq!(node_to_string(&mut ws, m).unwrap(), before);
    assert!(
        g.ws_apply_rule(store, &mut ws, "comb", m, &[l, r], 0)
            .unwrap()
    );
    // append of two open lists: suspended, then resumed once a list is known.
    assert_eq!(ws.suspended().len(), 1);
    assert_eq!(&*ws.suspended()[0].origin, "comb");
    let mark = ws.mark();
    let lp = node_from_desc(&mut ws, r#"PHON\["a"]"#, &[])
        .unwrap()
        .unwrap();
    assert!(ws.unify(l, lp).unwrap());
    let rp = node_from_desc(&mut ws, r#"PHON\["b", "c"]"#, &[])
        .unwrap()
        .unwrap();
    assert!(ws.unify(r, rp).unwrap());
    assert!(hpsg_grammar::resume(&mut ws));
    assert!(ws.suspended().is_empty());
    assert_eq!(
        node_to_string(&mut ws, m).unwrap(),
        r#"sign & CAT\s & SLASH\none & PHON\[$1 & "a" | $2 & ["b", "c"]] & DTRS\(dtrs & L\(sign & CAT\n & SLASH\none & PHON\[$1]) & R\(sign & CAT\v & SLASH\none & PHON\$2))"#
    );
    // Undo restores the suspended goal.
    ws.undo(mark).unwrap();
    assert_eq!(ws.suspended().len(), 1);
    // A known mother PHON with one consistent split resumes; an
    // inconsistent one fails.
    let bad = node_from_desc(&mut ws, r#"PHON\["x"]"#, &[])
        .unwrap()
        .unwrap();
    let lp = node_from_desc(&mut ws, r#"PHON\["a", "b"]"#, &[])
        .unwrap()
        .unwrap();
    assert!(ws.unify(l, lp).unwrap());
    assert!(ws.unify(m, bad).unwrap());
    assert!(!hpsg_grammar::resume(&mut ws));
    assert_eq!(ws.suspended().len(), 1);
    ws.undo(mark).unwrap();
    let mp = node_from_desc(&mut ws, r#"PHON\["a", "b"]"#, &[])
        .unwrap()
        .unwrap();
    let rp = node_from_desc(&mut ws, r#"PHON\["b"]"#, &[])
        .unwrap()
        .unwrap();
    assert!(ws.unify(m, mp).unwrap() && ws.unify(r, rp).unwrap());
    assert!(hpsg_grammar::resume(&mut ws));
    assert!(ws.suspended().is_empty());
    assert!(g.ws_is_root(store, &mut ws, m).unwrap());
    // Unary rule with a disjunction: alternatives in order.
    let d = ws.new_node(TypeId::BOT);
    let x = ws.new_node(TypeId::BOT);
    assert!(
        g.ws_apply_rule(store, &mut ws, "either", x, &[d], 1)
            .unwrap()
    );
    assert_eq!(
        node_to_string(&mut ws, d).unwrap(),
        r"sign & CAT\v & SLASH\none"
    );
}
