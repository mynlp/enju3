//! Loading databases of named feature structures.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tfs_core::{FsDb, Store, TypeSystem, Unifier};

use crate::fs::{FsError, parse_fs_db};

#[derive(Debug)]
pub enum DbError {
    Io(PathBuf, std::io::Error),
    Syntax(PathBuf, FsError),
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DbError::Io(p, e) => write!(f, "{}: {e}", p.display()),
            DbError::Syntax(p, e) => write!(f, "{}: {e}", p.display()),
        }
    }
}

impl std::error::Error for DbError {}

/// Loads a database from its text file.
pub fn load_fs_db(ts: Arc<TypeSystem>, text: &Path) -> Result<(Store, FsDb), DbError> {
    let src = std::fs::read_to_string(text).map_err(|e| DbError::Io(text.to_path_buf(), e))?;
    let mut store = Store::new(ts);
    let mut u = Unifier::new();
    let db = parse_fs_db(&mut store, &mut u, &src)
        .map_err(|e| DbError::Syntax(text.to_path_buf(), e))?;
    Ok((store, db))
}
