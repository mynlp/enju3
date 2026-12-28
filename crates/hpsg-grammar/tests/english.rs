//! The Enju grammar on lexical templates (those of grammars/english/testdata):
//! rule applications of the gold derivations there, and some that fail.

use std::path::Path;
use std::sync::Arc;

use hpsg_grammar::{Grammar, Phase};
use tfs_core::{Restrictor, Store, Unifier, fs};
use tfs_text::{load_fs_db, load_type_system};

#[test]
fn english_grammar() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../grammars/english");
    let ts = Arc::new(
        load_type_system(&std::fs::read_to_string(dir.join("types.tfs")).unwrap()).unwrap(),
    );
    let (mut store, templates) =
        load_fs_db(ts.clone(), &dir.join("testdata/templates.tfs")).unwrap();
    let mut u = Unifier::new();
    let feats: Vec<_> = ["CONT", "PHON", "DTRS", "LEX_SPEC"]
        .iter()
        .map(|f| ts.feat_id(f).unwrap())
        .collect();
    let restrictor = Restrictor::new(&ts, &feats);
    let src = std::fs::read_to_string(dir.join("grammar.tfs")).unwrap();
    let grammar = Grammar::load(&mut store, &mut u, &src, &restrictor)
        .unwrap_or_else(|e| panic!("grammar.tfs:{e}"));
    assert_eq!(grammar.rules().len(), 12);

    let mut word = |store: &mut Store, name: &str| {
        let fs = templates
            .get(name)
            .unwrap_or_else(|| panic!("no template {name}"));
        fs::copy_restricted(&mut u, store, fs, &restrictor)
    };
    let cases: &[(&[&str], &str, usize)] = &[
        (
            &["[NP.nom<V.bse>NP.acc]", "[<NP.3sg>]"],
            "head_comp_schema",
            1,
        ),
        (&["[<D>]N", "[D<N.3sg>]"], "spec_head_schema", 1),
        (&["[D<N.3sg>]", "[<D>]N"], "spec_head_schema", 0),
        (&["[<ADJP>]N", "[D<N.no3sg>]"], "mod_head_schema", 1),
        (
            &["[NP<V.modal.decl>VP.bse]_sctl", "V[<ADVP>]"],
            "head_mod_schema",
            1,
        ),
        (&["[D<N.3sg>]"], "empty_spec_head_schema", 1),
        (&["[D<N.3sg>]"], "free_relative_schema", 0),
    ];
    let words: Vec<Vec<_>> = cases
        .iter()
        .map(|(ws, _, _)| ws.iter().map(|w| word(&mut store, w)).collect())
        .collect();
    let (john, runs) = (
        word(&mut store, "[D<N.3sg>]"),
        word(&mut store, "[NP.nom<VP.bse>]-singular3rd_verb_rule"),
    );
    for ((names, rule, n), dtrs) in cases.iter().zip(&words) {
        let r = grammar.rule(rule).unwrap();
        let mothers = grammar
            .apply(&mut u, &mut store, r, Phase::Parse, dtrs)
            .unwrap();
        assert_eq!(mothers.len(), *n, "{rule} {names:?}");
    }
    // "John runs" and the noun phrase "John" are roots; the noun, wanting a
    // determiner, is not.
    let apply = |u: &mut Unifier, store: &mut Store, rule: &str, dtrs: &[_]| {
        let r = grammar.rule(rule).unwrap();
        let m = grammar.apply(u, store, r, Phase::Parse, dtrs).unwrap();
        assert_eq!(m.len(), 1, "{rule}");
        m[0]
    };
    let np = apply(&mut u, &mut store, "empty_spec_head_schema", &[john]);
    let s = apply(&mut u, &mut store, "subj_head_schema", &[np, runs]);
    assert!(
        grammar
            .is_root(&mut u, &mut store, Phase::Parse, s)
            .unwrap()
    );
    assert!(
        grammar
            .is_root(&mut u, &mut store, Phase::Parse, np)
            .unwrap()
    );
    assert!(
        !grammar
            .is_root(&mut u, &mut store, Phase::Parse, john)
            .unwrap()
    );
}
