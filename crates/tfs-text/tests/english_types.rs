//! Loads the type definitions of the English grammar.

use std::sync::Arc;

use tfs_core::{Lookup, Node, TypeId, ValueSpec};

fn load() -> tfs_core::TypeSystem {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../grammars/english/types.tfs"
    );
    let src = std::fs::read_to_string(path).unwrap();
    tfs_text::load_type_system(&src).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn english_types_load() {
    let ts = load();
    let t = |n| ts.type_id(n).unwrap_or_else(|| panic!("no type {n}"));
    let f = |n| ts.feat_id(n).unwrap_or_else(|| panic!("no feature {n}"));

    // Multiple inheritance in the head and relation hierarchies.
    assert_eq!(
        ts.glb(t("hpsg_verbal"), t("hpsg_nominal")),
        Some(t("hpsg_gerund"))
    );
    assert_eq!(
        ts.glb(t("hpsg_verbal"), t("hpsg_verb_or_comp")),
        Some(t("hpsg_verb"))
    );
    assert_eq!(
        ts.glb(t("arg1_intro"), t("arg3_intro")),
        Some(t("arg123_intro"))
    );
    assert_eq!(
        ts.glb(t("hpsg_decl"), t("hpsg_fin_past")),
        Some(t("hpsg_decl_past"))
    );
    assert_eq!(ts.glb(t("hpsg_noun"), t("hpsg_verb")), None);

    // Features are inherited from all parents.
    let gerund: Vec<_> = ts
        .features(t("hpsg_gerund"))
        .iter()
        .map(|&(g, _)| ts.feat_name(g))
        .collect();
    for feat in ["AGR", "MOD", "VFORM", "CASE"] {
        assert!(gerund.contains(&feat), "{feat} not in {gerund:?}");
    }
    assert_eq!(ts.introducer(f("ARG1")), t("arg1_intro"));

    // Cons-based lists became native typed lists, and lists of at most one
    // element became optional values.
    assert_eq!(
        ts.value_spec(t("hpsg_valence"), f("COMPS")),
        Some(ValueSpec::List(t("hpsg_synsem_base")))
    );
    assert_eq!(
        ts.value_spec(t("hpsg_valence"), f("SUBJ")),
        Some(ValueSpec::Type(t("synsem_opt")))
    );
    assert_eq!(ts.glb(t("synsem_opt"), t("some")), Some(t("synsem_some")));
    assert_eq!(ts.glb(t("synsem_opt"), t("local_opt")), Some(t("none")));
    assert_eq!(
        ts.glb(t("spr_unexp"), t("spr_saturated")),
        Some(t("spr_unexp_saturated"))
    );
    assert_eq!(ts.glb(t("spr_unexp"), t("spr_exp")), None);
    assert_eq!(
        ts.value_spec(t("hpsg_sign"), f("PHON")),
        Some(ValueSpec::List(TypeId::BOT))
    );
    assert_eq!(
        ts.value_spec(t("word"), f("POSITION")),
        Some(ValueSpec::Type(TypeId::INTEGER))
    );
}

/// Checks every pair against the definition of the GLB: a common subtype
/// that subsumes all common subtypes.
#[test]
fn glb_is_greatest_common_subtype_for_all_pairs() {
    let ts = load();
    let all: Vec<TypeId> = ts.type_ids().collect();
    for &a in &all {
        for &b in &all {
            let common: Vec<TypeId> = all
                .iter()
                .copied()
                .filter(|&c| ts.subsumes(a, c) && ts.subsumes(b, c))
                .collect();
            match ts.glb(a, b) {
                None => assert!(common.is_empty(), "{} {}", ts.type_name(a), ts.type_name(b)),
                Some(g) => {
                    assert!(common.contains(&g));
                    assert!(common.iter().all(|&c| ts.subsumes(g, c)));
                    assert_eq!(ts.glb(b, a), Some(g));
                }
            }
        }
    }
}

mod fs {
    use std::sync::Arc;

    use tfs_core::{FsPtr, Lookup, Node, NodeRef, QuickCheck, Restrictor, Store, Unifier, fs};
    use tfs_text::{TermBuilder, fs_to_string, intern_strings, parse_fs, parse_path, parse_term};

    const ROOT: &str = r"SYNSEM\(LOCAL\CAT\(HEAD\MOD\none &
                                        VAL\(SUBJ\none & COMPS\[] & SPR\spr_saturated & SPEC\none & CONJ\[])) &
                             NONLOCAL\(INHER\(REL\none & SLASH\none & F_REL\none) &
                                       TO_BIND\(REL\none & SLASH\none & F_REL\none)))";

    /// Subject-head schema (as in grammars/english/grammar.tfs), reduced to
    /// the valence part.
    const SUBJ_HEAD: &str = r"hpsg_phrase
        & SYNSEM\LOCAL\CAT\(HEAD\$Head & VAL\(SUBJ\none & COMPS\$Comps & SPR\$Spr & SPEC\$Spec & CONJ\$Conj))
        & DTRS\(hpsg_dtrs_binary
                & HEAD_DTR\SYNSEM\LOCAL\CAT\(HEAD\$Head
                    & VAL\(SUBJ\(some & ELEM\$Subj) & COMPS\($Comps & []) & SPR\($Spr & spr_saturated)
                          & SPEC\$Spec & CONJ\($Conj & [])))
                & NONHEAD_DTR\SYNSEM\$Subj)";

    const QC_PATHS: [&str; 25] = [
        r"SYNSEM\NONLOCAL\INHER\SLASH",
        r"SYNSEM\NONLOCAL\INHER\REL",
        r"SYNSEM\LOCAL\CAT\VAL\CONJ",
        r"SYNSEM\LOCAL\CAT\VAL\COMPS",
        r"SYNSEM\LOCAL\CAT\VAL\SUBJ",
        r"SYNSEM\LOCAL\CAT\VAL\SPR",
        r"SYNSEM\LOCAL\CAT\VAL\SPEC",
        r"SYNSEM\LOCAL\CAT\HEAD\MOD",
        r"SYNSEM\LOCAL\CAT\HEAD\POSTHEAD",
        r"SYNSEM\LOCAL\CAT\VAL\COMPS[0]\LOCAL\CAT\VAL\SUBJ",
        r"SYNSEM\LOCAL\CAT\VAL\COMPS[0]\LOCAL\CAT\VAL\COMPS",
        r"SYNSEM\LOCAL\CAT\HEAD",
        r"SYNSEM\LOCAL\CAT\HEAD\MOD\ELEM\CAT\HEAD",
        r"SYNSEM\LOCAL\CAT\HEAD\MOD\ELEM\CAT\VAL\CONJ",
        r"SYNSEM\LOCAL\CAT\HEAD\MOD\ELEM\CAT\VAL\COMPS",
        r"SYNSEM\LOCAL\CAT\HEAD\MOD\ELEM\CAT\VAL\SUBJ",
        r"SYNSEM\LOCAL\CAT\HEAD\MOD\ELEM\CAT\VAL\SPR",
        r"SYNSEM\LOCAL\CAT\HEAD\MOD\ELEM\CAT\VAL\SPEC",
        r"SYNSEM\NONLOCAL\INHER\SLASH\ELEM\CAT\HEAD",
        r"SYNSEM\NONLOCAL\INHER\REL\ELEM\CAT\HEAD",
        r"SYNSEM\LOCAL\CAT\HEAD\VFORM",
        r"SYNSEM\LOCAL\CAT\VAL\SUBJ\ELEM\LOCAL\CAT\HEAD",
        r"SYNSEM\LOCAL\CAT\VAL\SPR\SPR_SYNSEM\LOCAL\CAT\HEAD",
        r"SYNSEM\NONLOCAL\INHER\SLASH\ELEM\CAT\VAL\COMPS",
        r"SYNSEM\NONLOCAL\INHER\REL\ELEM\CAT\VAL\COMPS",
    ];

    struct Env {
        store: Store,
        u: Unifier,
    }

    impl Env {
        fn fs(&mut self, src: &str) -> FsPtr {
            parse_fs(&mut self.store, &mut self.u, src).unwrap_or_else(|e| panic!("{e}"))
        }

        /// Applies the schema: unifies the daughters into the rule and
        /// stores the mother, as the parser will do.
        fn apply(&mut self, rule: &str, head: FsPtr, nonhead: FsPtr) -> Option<FsPtr> {
            let term = parse_term(rule).unwrap();
            intern_strings(&mut self.store, &term);
            let (store, u) = (&self.store, &mut self.u);
            u.reset(store);
            let root = TermBuilder::new(store).build(u, &term).unwrap();
            let ts = store.type_system();
            let path = |u: &mut Unifier, names: &[&str]| {
                names
                    .iter()
                    .try_fold(root, |n, f| u.feature(store, n, ts.feat_id(f).unwrap()))
            };
            let h = path(u, &["DTRS", "HEAD_DTR"])?;
            let n = path(u, &["DTRS", "NONHEAD_DTR"])?;
            if !(u.unify(store, h, NodeRef::from(head))
                && u.unify(store, n, NodeRef::from(nonhead)))
            {
                return None;
            }
            Some(self.u.copy_out(&mut self.store, root))
        }
    }

    #[test]
    fn root_condition_and_subject_head_schema() {
        let mut env = Env {
            store: Store::new(Arc::new(super::load())),
            u: Unifier::new(),
        };

        // Features determine the types along the path.
        let root = env.fs(ROOT);
        let printed = fs_to_string(&env.store, root);
        assert!(
            printed.starts_with(
                "hpsg_sign & SYNSEM\\(hpsg_synsem & LOCAL\\(hpsg_local & CAT\\(hpsg_cat & HEAD\\(hpsg_head & MOD\\none)"
            ),
            "{printed}"
        );

        let verb = env.fs(
            r"hpsg_word & SYNSEM\(LOCAL\CAT\(HEAD\(hpsg_verb & MOD\none & VFORM\hpsg_fin)
                 & VAL\(SUBJ\(some & ELEM\(LOCAL\CAT\HEAD\hpsg_noun)) & COMPS\[] & SPR\spr_saturated & SPEC\none & CONJ\[]))
                 & NONLOCAL\(INHER\(REL\none & SLASH\none & F_REL\none) & TO_BIND\(REL\none & SLASH\none & F_REL\none)))",
        );
        let np = env
            .fs(r"hpsg_phrase & SYNSEM\LOCAL\CAT\(HEAD\(hpsg_noun & CASE\hpsg_nom) & VAL\SPR\spr_saturated)");
        let adj = env.fs(r"hpsg_word & SYNSEM\LOCAL\CAT\HEAD\hpsg_adj");

        // A verb still wanting its subject is not a root sign.
        assert!(fs::unify(&mut env.u, &mut env.store, verb, root).is_none());

        // Subject-head schema: the NP saturates the verb's SUBJ.
        let s = env.apply(SUBJ_HEAD, verb, np).expect("schema applies");
        let at = |env: &Env, path: &str| {
            let ts = env.store.type_system();
            let feats: Vec<_> = path.split('\\').map(|f| ts.feat_id(f).unwrap()).collect();
            match env.store.follow(s, &feats) {
                Lookup::Node(n) => n,
                other => panic!("{path}: {other:?}"),
            }
        };
        let ts = env.store.type_system();
        assert_eq!(
            env.store.node(at(&env, r"SYNSEM\LOCAL\CAT\VAL\SUBJ")),
            Node::Var(ts.type_id("none").unwrap())
        );
        // Head features are shared with the head daughter.
        assert_eq!(
            env.store.id(at(&env, r"SYNSEM\LOCAL\CAT\HEAD")),
            env.store
                .id(at(&env, r"DTRS\HEAD_DTR\SYNSEM\LOCAL\CAT\HEAD"))
        );
        assert_eq!(
            ts.type_name(env.store.type_of(at(&env, r"SYNSEM\LOCAL\CAT\HEAD\VFORM"))),
            "hpsg_fin"
        );
        // The subject is the non-head daughter.
        assert_eq!(
            ts.type_name(
                env.store
                    .type_of(at(&env, r"DTRS\NONHEAD_DTR\SYNSEM\LOCAL\CAT\HEAD\CASE"))
            ),
            "hpsg_nom"
        );
        // The mother would pass the root condition but for its NONLOCAL part,
        // which this reduced schema leaves open.
        assert!(fs::unify(&mut env.u, &mut env.store, s, root).is_some());

        // An adjective cannot be the subject of this verb.
        assert!(env.apply(SUBJ_HEAD, verb, adj).is_none());

        // Parse-time restriction drops DTRS (and CONT, PHON) from the mother.
        let ts = env.store.type_system();
        let feats: Vec<_> = ["DTRS", "CONT", "PHON"]
            .iter()
            .map(|f| ts.feat_id(f).unwrap())
            .collect();
        let r = Restrictor::new(ts, &feats);
        let none = Restrictor::new(ts, &[]);
        let before = env.store.len();
        let reduced = fs::copy_restricted(&mut env.u, &mut env.store, s, &r);
        let reduced_cells = env.store.len() - before;
        let before = env.store.len();
        fs::copy_restricted(&mut env.u, &mut env.store, s, &none);
        let full_cells = env.store.len() - before;
        assert!(
            reduced_cells * 2 < full_cells,
            "{reduced_cells} vs {full_cells} cells"
        );
        let printed = fs_to_string(&env.store, reduced);
        assert!(
            !printed.contains("DTRS") && printed.contains("VFORM\\hpsg_fin"),
            "{printed}"
        );

        // Quick check with the paths of the English grammar (grammar.toml).
        let qc = QuickCheck::new(
            QC_PATHS
                .iter()
                .map(|p| parse_path(env.store.type_system(), p).unwrap())
                .collect(),
        );
        let ts = env.store.type_system();
        let (vv, vr, vs) = (
            qc.vector(&env.store, verb),
            qc.vector(&env.store, root),
            qc.vector(&env.store, s),
        );
        assert!(
            !QuickCheck::compatible(ts, &vv, &vr),
            "SUBJ: non-empty vs empty"
        );
        assert!(QuickCheck::compatible(ts, &vs, &vr));
    }
}

/// The lexical templates of the test data (grammars/english/testdata).
#[test]
fn english_templates_load() {
    let ts = Arc::new(load());
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../grammars/english/testdata/templates.tfs"
    );
    let (store, db) = tfs_text::load_fs_db(ts.clone(), std::path::Path::new(path))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(db.len(), 246);
    let t = |n| ts.type_id(n).unwrap();
    let f = |n| ts.feat_id(n).unwrap();
    for name in [
        "[D<N.3sg>]",
        "[NP.nom<V.bse>NP.acc]-past_verb_rule",
        "V[<P>NP.acc]",
    ] {
        let fs = db.get(name).unwrap_or_else(|| panic!("no template {name}"));
        assert_eq!(store.type_of(fs), t("hpsg_word"), "{name}");
    }
    // A transitive verb wants one NP complement in the accusative.
    let v = db.get("[NP.nom<V.bse>NP.acc]-past_verb_rule").unwrap();
    let path = [f("SYNSEM"), f("LOCAL"), f("CAT"), f("VAL"), f("COMPS")];
    let Lookup::Node(comps) = store.follow(v, &path) else {
        panic!()
    };
    assert!(matches!(store.node(comps), Node::List { len: 1, .. }));
}
