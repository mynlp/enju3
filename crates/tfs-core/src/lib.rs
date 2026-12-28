//! Minimal typed feature structure library for HPSG parsing.
//!
//! Types with multiple inheritance (unique GLBs) and appropriateness;
//! feature structures as immutable blocks of 64-bit cells in a [`Store`];
//! quasi-destructive unification (Tomabechi 1991) with a choice point
//! trail; copying out with a restrictor; quick check vectors; and a
//! mutable [`Workspace`] of feature structures for grammar development.
//!
//! A stored feature structure is given by an [`FsPtr`] to its root; the
//! functions of [`fs`] unify, compare and edit stored feature structures,
//! and the [`Unifier`] does the work node by node.

pub(crate) mod cell;
pub mod db;
pub mod fs;
pub mod ops;
pub mod path;
pub mod qc;
pub mod store;
pub mod types;
pub mod unify;
pub mod workspace;

pub use db::FsDb;
pub use ops::ListView;
pub use path::Step;
pub use qc::{QcValue, QuickCheck};
pub use store::{FsPtr, Lookup, Node, Store, Symbols};
pub use types::{
    FeatId, TypeDecl, TypeError, TypeId, TypeSystem, TypeSystemBuilder, ValueRef, ValueSpec,
};
pub use unify::{Checkpoint, Clash, NodeRef, Restrictor, Unifier};
pub use workspace::{Atom, Handle, Mark, Suspended, Workspace, WsError};
