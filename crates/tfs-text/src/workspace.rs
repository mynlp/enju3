//! Descriptions and printing for a [`Workspace`].
//!
//! A description (the syntax of [`crate::fs`]) is built into new nodes of
//! the workspace; its variables may be bound to existing handles, so that
//! the description shares with them (and building it unifies them with its
//! constraints).

use std::fmt;

use tfs_core::{Handle, Step, Workspace, WsError};

use crate::fs::{FsError, FsErrorKind, TermBuilder, for_each_string, parse_term_deep};
use crate::print::fs_to_string;

#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceError {
    /// A bad description.
    FsPtr(FsError),
    Workspace(WsError),
}

impl fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorkspaceError::FsPtr(e) => write!(f, "{e}"),
            WorkspaceError::Workspace(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for WorkspaceError {}

impl From<FsError> for WorkspaceError {
    fn from(e: FsError) -> Self {
        WorkspaceError::FsPtr(e)
    }
}

impl From<WsError> for WorkspaceError {
    fn from(e: WsError) -> Self {
        WorkspaceError::Workspace(e)
    }
}

/// Builds a description as a new node.  The variables in `vars` (names
/// with or without `$`) denote the given nodes.  `None` (and no change) if
/// the description cannot be satisfied, also together with the bound
/// nodes.  Macros and disjunctions are errors.
pub fn node_from_desc(
    ws: &mut Workspace,
    src: &str,
    vars: &[(&str, Handle)],
) -> Result<Option<Handle>, WorkspaceError> {
    // A description may be deep (e.g. the printed sign of a long sentence):
    // its term (also visited and dropped recursively) is made on a stack
    // large enough for its depth.  Each level of nesting but the innermost
    // has a `(`, `[` or `\`, so their number bounds the depth.
    let bound = src.bytes().filter(|b| matches!(b, b'(' | b'[' | b'\\')).count() + 1;
    let depth = bound.min(MAX_DEEP);
    let stack = depth * STACK_PER_LEVEL;
    stacker::maybe_grow(stack + (128 << 10), stack + (1 << 20), || build_desc(ws, src, vars, depth))
}

/// The bound on the depth of a description, and the stack it takes per level.
const MAX_DEEP: usize = 500_000;
const STACK_PER_LEVEL: usize = 2048;

fn build_desc(
    ws: &mut Workspace,
    src: &str,
    vars: &[(&str, Handle)],
    max_depth: usize,
) -> Result<Option<Handle>, WorkspaceError> {
    let term = parse_term_deep(src, max_depth).map_err(FsError::from)?;
    for_each_string(&term, &mut |s| {
        ws.intern(s);
    });
    let nodes = vars
        .iter()
        .map(|&(name, h)| Ok((name.strip_prefix('$').unwrap_or(name), ws.node_ref(h)?)))
        .collect::<Result<Vec<_>, WsError>>()?;
    ws.attempt(|ws| {
        let r = ws.with_unifier(|store, u| {
            let mut b = TermBuilder::new(store);
            for &(name, n) in &nodes {
                b.bind(name, n);
            }
            b.build(u, &term)
        });
        match r {
            Ok(n) => Ok(Some(ws.adopt(n))),
            Err(FsError {
                kind: FsErrorKind::Inconsistent,
                ..
            }) => Ok(None),
            Err(e) => Err(e.into()),
        }
    })
}

/// Unifies the node at `path` with a description (see [`node_from_desc`]).
/// False (and no change) on failure.
pub fn unify_path_desc(
    ws: &mut Workspace,
    h: Handle,
    path: &[Step],
    src: &str,
    vars: &[(&str, Handle)],
) -> Result<bool, WorkspaceError> {
    let r = ws.attempt(|ws| {
        let Some(v) = node_from_desc(ws, src, vars)? else {
            return Ok(None);
        };
        Ok::<_, WorkspaceError>(ws.unify_path(h, path, v)?.then_some(()))
    })?;
    Ok(r.is_some())
}

/// [`Workspace::overwrite`] with a description (see [`node_from_desc`]).
pub fn overwrite_desc(
    ws: &mut Workspace,
    h: Handle,
    path: &[Step],
    src: &str,
    vars: &[(&str, Handle)],
) -> Result<bool, WorkspaceError> {
    let r = ws.attempt(|ws| {
        let Some(v) = node_from_desc(ws, src, vars)? else {
            return Ok(None);
        };
        Ok::<_, WorkspaceError>(ws.overwrite(h, path, v)?.then_some(()))
    })?;
    Ok(r.is_some())
}

/// Prints the feature structure of a node on one line (see
/// [`crate::fs_to_string`]).
pub fn node_to_string(ws: &mut Workspace, h: Handle) -> Result<String, WsError> {
    ws.with_stored(h, fs_to_string)
}
