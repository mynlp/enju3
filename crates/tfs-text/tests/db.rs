//! Databases of named feature structures: the text format and loading.

mod common;

use std::path::PathBuf;

use common::Env;
use tfs_text::{FsError, FsErrorKind, fs_db_to_string, load_fs_db, parse_fs_db};

const DB: &str = r#"
    % comment
    plain := s & F\a.
    "with \"quotes\"" := p & L\($X & [b | $T]) & R\[$X | $T].
    strings := u & K\"text" & N\-3.
"#;

fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tfs-test-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn text_round_trip() {
    let mut env = Env::new();
    let db = parse_fs_db(&mut env.store, &mut env.u, DB).unwrap();
    assert_eq!(db.len(), 3);
    let x = db.get("with \"quotes\"").unwrap();
    assert_eq!(env.show(x), r"p & L\($1 & [b | $2 & list]) & R\[$1 | $2]");

    let text = fs_db_to_string(&env.store, &db);
    let db2 = parse_fs_db(&mut env.store, &mut env.u, &text).unwrap();
    for ((n1, f1), (n2, f2)) in db.iter().zip(db2.iter()) {
        assert_eq!(n1, n2);
        assert!(env.store.equivalent(f1, f2), "{n1}");
    }

    let err = parse_fs_db(&mut env.store, &mut env.u, "a := s.\na := s.").unwrap_err();
    assert!(
        matches!(
            err,
            FsError {
                line: 2,
                kind: FsErrorKind::DuplicateName(_),
                ..
            }
        ),
        "{err}"
    );
    let err = parse_fs_db(&mut env.store, &mut env.u, "a := s\nb := s.").unwrap_err();
    assert!(
        matches!(
            err,
            FsError {
                kind: FsErrorKind::Syntax(_),
                ..
            }
        ),
        "{err}"
    );
}

#[test]
fn loading() {
    let ts = Env::new().store.type_system().clone();
    let dir = temp_dir("load");
    let text = dir.join("db.tfs");
    std::fs::write(&text, DB).unwrap();
    let (store, db) = load_fs_db(ts.clone(), &text).unwrap();
    assert_eq!(db.len(), 3);
    assert!(store.len() > 0);
    // errors name the file
    std::fs::write(&text, "bad := s & F\\nosuchtype.").unwrap();
    let err = load_fs_db(ts.clone(), &text).err().unwrap().to_string();
    assert!(err.starts_with(&format!("{}: 1:", text.display())), "{err}");
    let missing = dir.join("missing.tfs");
    let err = load_fs_db(ts, &missing).err().unwrap().to_string();
    assert!(err.starts_with(&format!("{}: ", missing.display())), "{err}");
}
