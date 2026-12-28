//! Text formats for tfs-core.

pub mod db;
pub mod fs;
pub mod lexer;
pub mod path;
pub mod print;
pub mod typedef;
pub mod workspace;

pub use db::{DbError, load_fs_db};
pub use fs::{
    FsError, FsErrorKind, Term, TermBuilder, TermKind, for_each_string, intern_strings, parse_fs,
    parse_fs_db, parse_term,
};
pub use lexer::{ParseError, Parser, Tok};
pub use path::{PathError, format_path, parse_path};
pub use print::{FsGraph, fs_db_to_string, fs_graph_json, fs_to_string, json_string};
pub use typedef::{LoadError, load_type_system, parse_type_decls};

/// Runs `f` with at least a few megabytes of stack: the loading of grammars
/// and databases recurses (as deep as their bounds allow), also on threads
/// with small stacks.  Once per load: it may take a new stack each time.
pub fn with_stack<R>(f: impl FnOnce() -> R) -> R {
    stacker::maybe_grow(4 << 20, 16 << 20, f)
}

/// Runs `f`, on a new segment of stack if this thread's is nearly used up:
/// called at each level of the recursions over descriptions, which are run
/// for each word while parsing.  The check takes a few nanoseconds, and a
/// segment is taken only near the end of the stack (as rustc's
/// `ensure_sufficient_stack`).
pub(crate) fn recurse<R>(f: impl FnOnce() -> R) -> R {
    stacker::maybe_grow(128 << 10, 1 << 20, f)
}
