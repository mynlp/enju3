//! Restrictor, hashing, quick check and grammar development operations.

mod common;

use common::{Env, random_fss};
use tfs_core::{FsPtr, QuickCheck, Restrictor, Step, fs};
use tfs_text::parse_path;

impl Env {
    fn path(&self, p: &str) -> Vec<Step> {
        parse_path(self.store.type_system(), p).unwrap()
    }

    fn restrictor(&self, feats: &[&str]) -> Restrictor {
        let ts = self.store.type_system();
        let feats: Vec<_> = feats.iter().map(|f| ts.feat_id(f).unwrap()).collect();
        Restrictor::new(ts, &feats)
    }

    fn overwrite(&mut self, fs: FsPtr, path: &str, value: FsPtr) -> Option<FsPtr> {
        let path = self.path(path);
        fs::overwrite(&mut self.u, &mut self.store, fs, &path, value)
    }

    fn restrict_at(&mut self, fs: FsPtr, path: &str) -> Option<FsPtr> {
        let path = self.path(path);
        fs::restrict_at(&mut self.u, &mut self.store, fs, &path)
    }

    fn generalize_type_at(&mut self, fs: FsPtr, path: &str, ty: &str) -> Option<FsPtr> {
        let path = self.path(path);
        let ty = self.store.type_system().type_id(ty).unwrap();
        fs::generalize_type_at(&mut self.u, &mut self.store, fs, &path, ty)
    }

    fn copy_restricted(&mut self, src: &str, feats: &[&str]) -> String {
        let fs = self.fs(src);
        let r = self.restrictor(feats);
        let c = fs::copy_restricted(&mut self.u, &mut self.store, fs, &r);
        self.show(c)
    }
}

#[test]
fn paths() {
    let env = Env::new();
    let ts = env.store.type_system();
    let f = |n| Step::Feat(ts.feat_id(n).unwrap());
    assert_eq!(
        env.path(r"F\H[1]\G"),
        vec![f("F"), f("H"), Step::Elem(1), f("G")]
    );
    assert_eq!(
        env.path(r"H[0][2]\"),
        vec![f("H"), Step::Elem(0), Step::Elem(2)]
    );
    assert_eq!(env.path(""), vec![]);
    assert!(parse_path(ts, r"F\NOSUCH").is_err());
    assert!(parse_path(ts, r"H[x]").is_err());
    // from an element of a list, as tfs_text::format_path writes it
    let p = vec![Step::Elem(1), f("F")];
    assert_eq!(env.path(r"[1]\F"), p);
    assert_eq!(tfs_text::format_path(ts, &p), r"[1]\F");
    assert!(parse_path(ts, r"\F").is_err());
    assert!(parse_path(ts, r"F\[1]").is_err());
}

#[test]
fn restrictor_removes_features_everywhere() {
    let mut env = Env::new();
    assert_eq!(
        env.copy_restricted(r"s & F\$X & G\($X & b)", &["F"]),
        r"s & G\b"
    );
    assert_eq!(
        env.copy_restricted(r"s & F\$X & G\($X & b)", &["G"]),
        r"s & F\b"
    );
    // Removing all features of a node collapses it.
    assert_eq!(
        env.copy_restricted(r"s & F\$X & G\($X & b)", &["F", "G"]),
        "s"
    );
    // Nested occurrences are removed too.
    assert_eq!(
        env.copy_restricted(r"s & F\(s & F\c & G\b) & G\c", &["G"]),
        r"s & F\(s & F\c)"
    );
    assert_eq!(
        env.copy_restricted(r"p & L\[s & G\b, $X] & R\$X", &["G"]),
        r"p & L\[s, $1] & R\$1"
    );
}

#[test]
fn overwrite_restrict_generalize() {
    let mut env = Env::new();
    let x = env.fs(r"s & F\$X & G\($X & b)");
    let c = env.fs("c");
    let o = env.overwrite(x, "F", c).unwrap();
    assert_eq!(env.show(o), r"s & F\c & G\b");
    // The value must satisfy the feature's constraint (G takes `a`).
    let vf = env.fs("vform");
    assert!(env.overwrite(x, "G", vf).is_none());
    // Overwriting through an unexpanded node expands it.
    let s = env.fs("s");
    let o = env.overwrite(s, r"F\G", c).unwrap();
    assert_eq!(env.show(o), r"s & F\(s & G\c)");
    // Changes apply to the node, so sharers see them.
    let p = env.fs(r"p & L\($X & s & G\b) & R\$X");
    let o = env.overwrite(p, r"L\G", c).unwrap();
    assert_eq!(env.show(o), r"p & L\($1 & s & G\c) & R\$1");

    let r = env.restrict_at(x, "G").unwrap();
    assert_eq!(env.show(r), r"s & F\b");
    let r = env.restrict_at(s, r"F\G").unwrap();
    assert_eq!(r, s, "nothing to restrict");

    let v = env.fs(r#"v & F\a & K\"x""#);
    let g = env.generalize_type_at(v, "", "t").unwrap();
    assert_eq!(env.show(g), r"t & F\a");
    assert!(
        env.generalize_type_at(v, "", "w").is_none(),
        "w does not subsume v"
    );
    let g = env.generalize_type_at(p, r"L\G", "b").unwrap();
    assert_eq!(env.show(g), r"p & L\($1 & s & G\b) & R\$1");
}

#[test]
fn list_elements_on_paths() {
    let mut env = Env::new();
    let fs = env.fs(r"t & H\[b | $T]");
    let c = env.fs("c");
    // Position 1 is in the open tail, which is extended.
    let o = env.overwrite(fs, r"H[1]\F", c);
    assert!(o.is_none(), "elements of H are of type a, which has no F");
    let o = env.generalize_type_at(fs, "H[1]", "a");
    assert_eq!(env.show(o.unwrap()), r"t & H\[b, a | list(a)]");
}

#[test]
fn subsumption() {
    let mut env = Env::new();
    let sub = |env: &mut Env, a: &str, b: &str| {
        let (a, b) = (env.fs(a), env.fs(b));
        fs::subsumes(&mut env.u, &mut env.store, a, b)
    };
    assert!(sub(&mut env, "s", r"s & F\a"));
    assert!(!sub(&mut env, r"s & F\a", "s"));
    assert!(sub(&mut env, r"s & F\a & G\a", r"s & F\$X & G\($X & a)"));
    assert!(!sub(&mut env, r"s & F\$X & G\($X & a)", r"s & F\a & G\a"));
    assert!(sub(&mut env, "list", "[a, b]"));
    assert!(sub(&mut env, "[a | list]", "[a, b]"));
    assert!(!sub(&mut env, "[a, b]", "[a | list]"));
    assert!(!sub(&mut env, "b", "c"));

    let len = env.store.len();
    let fss = random_fss(&mut env, 40);
    for &a in &fss {
        for &b in &fss {
            if let Some(r) = fs::unify(&mut env.u, &mut env.store, a, b) {
                assert!(
                    fs::subsumes(&mut env.u, &mut env.store, a, r),
                    "{} / {}",
                    env.show(a),
                    env.show(r)
                );
                assert!(fs::subsumes(&mut env.u, &mut env.store, b, r));
                assert_eq!(
                    fs::subsumes(&mut env.u, &mut env.store, r, a),
                    env.store.equivalent(r, a)
                );
            }
        }
    }
    assert!(env.store.len() > len);
}

#[test]
fn hash_agrees_with_equivalence() {
    let mut env = Env::new();
    let fss = random_fss(&mut env, 60);
    let mut results = Vec::new();
    for (i, &a) in fss.iter().enumerate() {
        for &b in &fss[i..] {
            if let (Some(ab), Some(ba)) = (
                fs::unify(&mut env.u, &mut env.store, a, b),
                fs::unify(&mut env.u, &mut env.store, b, a),
            ) {
                assert_eq!(env.store.hash_fs(ab), env.store.hash_fs(ba));
                results.push(ab);
            }
        }
    }
    // Hashes separate inequivalent structures (no collisions expected here).
    for (i, &x) in results.iter().enumerate() {
        for &y in &results[i + 1..] {
            assert_eq!(
                env.store.hash_fs(x) == env.store.hash_fs(y),
                env.store.equivalent(x, y)
            );
        }
    }
    // Strings are hashed by content.
    let a = env.fs(r#"K\"same""#);
    let b = env.fs(r#"K\"same""#);
    assert_eq!(env.store.hash_fs(a), env.store.hash_fs(b));
}

#[test]
fn quick_check_is_sound() {
    let mut env = Env::new();
    let paths = [
        "", "F", "G", "H", "H[0]", "H[1]", r"F\F", r"F\H[0]", "K", r"F\G",
    ];
    let qc = QuickCheck::new(paths.iter().map(|p| env.path(p)).collect());
    let fss = random_fss(&mut env, 150);
    let vectors: Vec<_> = fss.iter().map(|&f| qc.vector(&env.store, f)).collect();
    let (mut rejected, mut failed) = (0, 0);
    for (i, &a) in fss.iter().enumerate() {
        for (j, &b) in fss.iter().enumerate() {
            let unifiable = fs::unifiable(&mut env.u, &env.store, a, b);
            failed += !unifiable as usize;
            if !QuickCheck::compatible(env.store.type_system(), &vectors[i], &vectors[j]) {
                rejected += 1;
                assert!(!unifiable, "{} / {}", env.show(a), env.show(b));
            }
        }
    }
    eprintln!("quick check rejected {rejected} of {failed} failing pairs");
    assert!(
        rejected * 2 > failed,
        "quick check rejected only {rejected} of {failed} failing pairs"
    );

    // Empty and non-empty lists are told apart.
    let (x, y) = (env.fs(r"t & H\[]"), env.fs(r"t & H\[a]"));
    let (vx, vy) = (qc.vector(&env.store, x), qc.vector(&env.store, y));
    assert!(!QuickCheck::compatible(env.store.type_system(), &vx, &vy));
}

#[test]
fn graph_of_roots_inside_each_other() {
    let mut env = Env::new();
    // F\(s & G\b): the value of F\F is most general and not shared
    let x = env.fs(r"s & F\(s & G\b)");
    let f = env.store.arg(x, 0);
    let both = tfs_text::fs_graph_json(&env.store, &[x, f]);
    assert_eq!(
        both.json,
        r#"[{"type":"s","feats":[["F",1]]},{"type":"s","feats":[["G",2]]},{"type":"b"}]"#
    );
    assert_eq!((both.index(&env.store, x), both.index(&env.store, f)), (Some(0), Some(1)));
    assert_eq!(tfs_text::fs_graph_json(&env.store, &[x]).json, both.json);
}
