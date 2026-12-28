//! Operations on whole stored feature structures: unification,
//! subsumption, overwriting, restriction, generalization and copying.
//!
//! Each operation takes feature structures of a [`Store`] by the pointers to
//! their roots and stores its result as a new feature structure; stored
//! feature structures are never modified.  Each one starts a new generation
//! of the [`Unifier`] (see [`Unifier::reset`]), so the `NodeRef`s of the
//! current generation are invalid after it.

use crate::path::{Step, split_feature};
use crate::store::{FsPtr, Lookup, Store};
use crate::types::TypeId;
use crate::unify::{Restrictor, Unifier};

/// Unifies two stored feature structures and stores the result.
pub fn unify(u: &mut Unifier, store: &mut Store, a: FsPtr, b: FsPtr) -> Option<FsPtr> {
    u.reset(store);
    if u.unify(store, a.into(), b.into()) {
        Some(u.copy_out(store, a.into()))
    } else {
        None
    }
}

/// True if two stored feature structures are unifiable.
pub fn unifiable(u: &mut Unifier, store: &Store, a: FsPtr, b: FsPtr) -> bool {
    u.reset(store);
    u.unify(store, a.into(), b.into())
}

/// True if `general` subsumes `specific`, i.e. their unification is
/// equivalent to `specific`.
pub fn subsumes(u: &mut Unifier, store: &mut Store, general: FsPtr, specific: FsPtr) -> bool {
    let len = store.len();
    let result = unify(u, store, general, specific).is_some_and(|r| store.equivalent(r, specific));
    store.truncate(len);
    result
}

/// Stores `fs` with the value at `path` replaced by `value`.  The path must
/// end in a feature.  `None` if the path cannot exist or `value` violates
/// the feature's constraint.
pub fn overwrite(
    u: &mut Unifier,
    store: &mut Store,
    fs: FsPtr,
    path: &[Step],
    value: FsPtr,
) -> Option<FsPtr> {
    let (parent, f) = split_feature(path)?;
    u.reset(store);
    let p = u.path_node(store, fs.into(), parent)?;
    u.replace_feature(store, p, f, Some(value.into()))
        .then(|| u.copy_out(store, fs.into()))
}

/// Stores `fs` with the value at `path` made most general.  The path must
/// end in a feature.  If the path does not exist (the features of a node on
/// it are not expanded), returns `fs`.
pub fn restrict_at(u: &mut Unifier, store: &mut Store, fs: FsPtr, path: &[Step]) -> Option<FsPtr> {
    let (parent, f) = split_feature(path)?;
    if !matches!(store.follow_path(fs, path), Lookup::Node(_)) {
        return Some(fs);
    }
    u.reset(store);
    let p = u.path_node(store, fs.into(), parent)?;
    u.replace_feature(store, p, f, None)
        .then(|| u.copy_out(store, fs.into()))
}

/// Stores `fs` with the type of the node at `path` changed to its supertype
/// `t` (see [`Unifier::generalize_type`]).  `None` if the path cannot exist
/// or `t` does not subsume the node's type.
pub fn generalize_type_at(
    u: &mut Unifier,
    store: &mut Store,
    fs: FsPtr,
    path: &[Step],
    t: TypeId,
) -> Option<FsPtr> {
    u.reset(store);
    let n = u.path_node(store, fs.into(), path)?;
    u.generalize_type(store, n, t)
        .then(|| u.copy_out(store, fs.into()))
}

/// Stores a copy of `fs` in which the features of `restrictor` have their
/// most general values wherever they occur (its cells from the pointer
/// returned to the end of the store, as [`Unifier::copy_out`]).
pub fn copy_restricted(
    u: &mut Unifier,
    store: &mut Store,
    fs: FsPtr,
    restrictor: &Restrictor,
) -> FsPtr {
    u.reset(store);
    u.copy_out_with(store, fs.into(), Some(restrictor))
}
