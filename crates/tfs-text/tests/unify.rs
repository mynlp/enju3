//! Unification, parsing and printing on a small type hierarchy.

mod common;

use common::{Env, random_fss, same};
use tfs_text::{FsError, FsErrorKind};

#[test]
fn types_and_features() {
    let mut env = Env::new();
    assert_eq!(env.unify_str("b", "c").as_deref(), Some("d"));
    assert_eq!(env.unify_str("e", "c"), None);
    // Features imply their introducer; the result has the GLB type.
    assert_eq!(
        env.unify_str("H\\[b]", "K\\\"x\"").as_deref(),
        Some("v & H\\[b] & K\\\"x\"")
    );
    assert_eq!(
        env.unify_str("s & G\\b", "s & G\\c").as_deref(),
        Some("s & G\\d")
    );
    assert_eq!(env.unify_str("s & G\\e", "s & G\\c"), None);
    // A subtype narrows the value constraint of an inherited feature.
    assert_eq!(env.unify_str("w & V\\vform", "w2").as_deref(), Some("w2"));
    assert_eq!(env.unify_str("w & V\\base", "w2"), None);
    // Unexpanded nodes unify with expanded ones of a more specific type.
    assert_eq!(env.unify_str("t", "v & F\\a").as_deref(), Some("v & F\\a"));
    assert_eq!(env.unify_str("s & F\\a", "v").as_deref(), Some("v & F\\a"));
}

#[test]
fn structure_sharing() {
    let mut env = Env::new();
    assert_eq!(
        env.unify_str("F\\$X & G\\$X", "s & G\\b").as_deref(),
        Some("s & F\\($1 & b) & G\\$1")
    );
    // Sharing created by unification itself.
    assert_eq!(
        env.unify_str("F\\$X & G\\$Y", "F\\$Z & G\\$Z").as_deref(),
        Some("s & F\\($1 & a) & G\\$1")
    );
    assert_eq!(env.unify_str("F\\$X & G\\$X", "F\\e & G\\c"), None);
    // A cyclic structure.
    let cyc = env.fs("$X & F\\$X");
    assert_eq!(env.show(cyc), "$1 & s & F\\$1");
    let r = env.unify(cyc, cyc).unwrap();
    assert!(env.store.equivalent(r, cyc));
}

#[test]
fn lists() {
    let mut env = Env::new();
    // Closed lists unify element-wise; lengths must agree.
    assert_eq!(
        env.unify_str("[b, $X]", "[c, e]").as_deref(),
        Some("[d, e]")
    );
    assert_eq!(env.unify_str("[a]", "[a, a]"), None);
    assert_eq!(env.unify_str("[]", "[a]"), None);
    // Open tails absorb the rest; the tail is shared.
    // Lists have no features.
    assert!(matches!(
        env.try_fs("[$S | $T] & F\\$T"),
        Err(FsError {
            kind: FsErrorKind::Inconsistent,
            ..
        })
    ));
    assert_eq!(
        env.unify_str("[a | $T]", "[$X, b | $U]").as_deref(),
        Some("[a, b | list]")
    );
    assert_eq!(
        env.unify_str("F\\[$S | $T] & G\\$S", "F\\[b, c]")
            .as_deref(),
        Some("s & F\\[$1 & b, c] & G\\$1")
    );
    assert_eq!(env.unify_str("list", "[a]").as_deref(), Some("[a]"));
    assert_eq!(env.unify_str("list", "[]").as_deref(), Some("[]"));
    // Typed lists constrain their elements and open tails.
    assert_eq!(
        env.unify_str("H\\[$X | $T]", "t").as_deref(),
        Some("t & H\\[a | list(a)]")
    );
    assert_eq!(
        env.unify_str("t & H\\[b | $T]", "t & H\\[c, e]"),
        Some("t & H\\[d, e]".into())
    );
    assert_eq!(
        env.try_fs("H\\[vform]").unwrap_err(),
        FsError {
            line: 1,
            col: 1,
            kind: FsErrorKind::Inconsistent
        }
    );
    assert_eq!(
        env.unify_str("list(b)", "list(c)").as_deref(),
        Some("list(d)")
    );
    assert_eq!(
        env.unify_str("list(b)", "[a, c]").as_deref(),
        Some("[b, d]")
    );
}

#[test]
fn data_values() {
    let mut env = Env::new();
    assert_eq!(
        env.unify_str("string", "\"abc\"").as_deref(),
        Some("\"abc\"")
    );
    assert_eq!(env.unify_str("\"a\"", "\"b\""), None);
    assert_eq!(env.unify_str("\"a\"", "a"), None);
    assert_eq!(env.unify_str("integer", "-42").as_deref(), Some("-42"));
    assert_eq!(env.unify_str("3", "3").as_deref(), Some("3"));
    assert_eq!(env.unify_str("3", "4"), None);
    assert_eq!(env.unify_str("float", "1.5").as_deref(), Some("1.5"));
    assert_eq!(
        env.unify_str("K\\\"say \\\"hi\\\"\"", "u").as_deref(),
        Some("u & K\\\"say \\\"hi\\\"\"")
    );
    assert!(matches!(
        env.try_fs("K\\1"),
        Err(FsError {
            kind: FsErrorKind::Inconsistent,
            ..
        })
    ));
    assert!(matches!(
        env.try_fs("N\\\"x\""),
        Err(FsError {
            kind: FsErrorKind::Inconsistent,
            ..
        })
    ));
}

#[test]
fn errors() {
    let mut env = Env::new();
    assert!(matches!(
        env.try_fs("nosuch"),
        Err(FsError {
            kind: FsErrorKind::UnknownType(_),
            ..
        })
    ));
    assert!(matches!(
        env.try_fs("NOSUCH\\a"),
        Err(FsError {
            kind: FsErrorKind::UnknownFeature(_),
            ..
        })
    ));
    assert!(matches!(
        env.try_fs("F\\a & a"),
        Err(FsError {
            line: 1,
            col: 7,
            kind: FsErrorKind::Inconsistent
        })
    ));
    assert!(matches!(
        env.try_fs("F\\(a"),
        Err(FsError {
            kind: FsErrorKind::Syntax(_),
            ..
        })
    ));
}

#[test]
fn printing_roundtrips() {
    let mut env = Env::new();
    for fs in random_fss(&mut env, 300) {
        let text = env.show(fs);
        let back = env.fs(&text);
        assert!(
            env.store.equivalent(fs, back),
            "{text} reparsed as {}",
            env.show(back)
        );
    }
}

#[test]
fn unification_laws() {
    let mut env = Env::new();
    let fss = random_fss(&mut env, 60);
    let mut successes = 0;
    for (i, &a) in fss.iter().enumerate() {
        let aa = env.unify(a, a);
        assert!(same(&env, aa, Some(a)), "idempotence: {}", env.show(a));
        for &b in &fss[i + 1..] {
            let ab = env.unify(a, b);
            let ba = env.unify(b, a);
            assert!(
                same(&env, ab, ba),
                "commutativity: {} / {}",
                env.show(a),
                env.show(b)
            );
            if let Some(r) = ab {
                successes += 1;
                // The result is subsumed by both inputs.
                for x in [a, b] {
                    let rx = env.unify(r, x);
                    assert!(
                        same(&env, rx, Some(r)),
                        "absorption: {} / {}",
                        env.show(r),
                        env.show(x)
                    );
                }
            }
        }
    }
    // Make sure the test is not vacuous.
    assert!(successes > 100, "only {successes} successful unifications");
}

#[test]
fn associativity() {
    let mut env = Env::new();
    let fss = random_fss(&mut env, 20);
    for &a in &fss {
        for &b in &fss {
            for &c in &fss {
                let ab = env.unify(a, b);
                let ab_c = ab.and_then(|ab| env.unify(ab, c));
                let bc = env.unify(b, c);
                let a_bc = bc.and_then(|bc| env.unify(a, bc));
                assert!(
                    same(&env, ab_c, a_bc),
                    "{} / {} / {}",
                    env.show(a),
                    env.show(b),
                    env.show(c)
                );
            }
        }
    }
}

#[test]
fn stored_results_are_used_in_the_same_generation() {
    // a feature structure stored by copy_out is unified, and stored again,
    // before the next reset
    let mut env = Env::new();
    let (a, b) = (env.fs("s & F\\b"), env.fs("s & G\\c"));
    env.u.reset(&env.store);
    assert!(env.u.unify(&env.store, a.into(), b.into()));
    let ab = env.u.copy_out(&mut env.store, a.into());
    let c = env.fs("s & F\\c");
    env.u.reset(&env.store);
    assert!(env.u.unify(&env.store, a.into(), b.into()));
    let ab2 = env.u.copy_out(&mut env.store, a.into());
    assert!(env.u.unify(&env.store, ab2.into(), c.into()));
    let abc = env.u.copy_out(&mut env.store, ab2.into());
    assert_eq!(env.show(ab), "s & F\\b & G\\c");
    assert_eq!(env.show(abc), "s & F\\d & G\\c");
}
