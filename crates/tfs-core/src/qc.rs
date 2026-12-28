//! Quick check: a cheap pre-filter for unification.
//!
//! For a fixed list of paths, the value found at each path is summarized as
//! a [`QcValue`].  Two feature structures whose values at some path are
//! incompatible cannot be unified, so the unification need not be tried.
//! The filter is sound but incomplete: compatible vectors do not imply that
//! unification succeeds.

use crate::path::Step;
use crate::store::{FsPtr, Lookup, Node, Store};
use crate::types::{TypeId, TypeSystem, ValueSpec};

/// Summary of the value at a path: a type, or the shape of a list.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct QcValue(u32);

impl QcValue {
    /// Empty list.
    pub const NIL: QcValue = QcValue(u32::MAX);
    /// List with at least one element.
    pub const CONS: QcValue = QcValue(u32::MAX - 1);
    /// List of unknown length.
    pub const OPEN: QcValue = QcValue(u32::MAX - 2);
    /// No constraint (also used where the path does not exist).
    pub const BOT: QcValue = QcValue(TypeId::BOT.0);

    /// The summary of a node of type `t` (type ids are far below the list
    /// shapes: a type system has fewer than 2^32 - 3 types).
    pub fn of_type(t: TypeId) -> QcValue {
        debug_assert!(t.0 < QcValue::OPEN.0);
        if t == TypeId::LIST {
            QcValue::OPEN
        } else {
            QcValue(t.0)
        }
    }

    /// The summary as a number (a type id or a list shape), e.g. as a feature.
    pub fn raw(self) -> u32 {
        self.0
    }

    fn is_list(self) -> bool {
        self.0 >= u32::MAX - 2
    }

    /// False if no node can have both summaries.
    #[inline]
    pub fn compatible(ts: &TypeSystem, a: QcValue, b: QcValue) -> bool {
        match (a.is_list(), b.is_list()) {
            (false, false) => ts.glb(TypeId(a.0), TypeId(b.0)).is_some(),
            (true, true) => !matches!(
                (a, b),
                (QcValue::NIL, QcValue::CONS) | (QcValue::CONS, QcValue::NIL)
            ),
            (true, false) => matches!(TypeId(b.0), TypeId::BOT | TypeId::LIST),
            (false, true) => matches!(TypeId(a.0), TypeId::BOT | TypeId::LIST),
        }
    }
}

/// A list of quick check paths.
#[derive(Clone, Debug, Default)]
pub struct QuickCheck {
    paths: Vec<Vec<Step>>,
}

impl QuickCheck {
    pub fn new(paths: Vec<Vec<Step>>) -> Self {
        QuickCheck { paths }
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub fn paths(&self) -> &[Vec<Step>] {
        &self.paths
    }

    /// The summaries of the values at all paths of `fs`.
    pub fn vector(&self, store: &Store, fs: FsPtr) -> Vec<QcValue> {
        self.paths.iter().map(|p| value_at(store, fs, p)).collect()
    }

    /// False if two vectors (of the same paths) show that unification must
    /// fail.
    #[inline]
    pub fn compatible(ts: &TypeSystem, a: &[QcValue], b: &[QcValue]) -> bool {
        debug_assert_eq!(a.len(), b.len(), "quick check vectors of different paths");
        a.iter()
            .zip(b)
            .all(|(&x, &y)| QcValue::compatible(ts, x, y))
    }
}

fn value_at(store: &Store, fs: FsPtr, path: &[Step]) -> QcValue {
    match store.follow_path(fs, path) {
        Lookup::Node(n) => match store.node(n) {
            Node::Var(t) | Node::Struct(t) => QcValue::of_type(t),
            Node::List { .. } => QcValue::CONS,
            Node::OpenList(_) => QcValue::OPEN,
            Node::Nil => QcValue::NIL,
            Node::String(_) => QcValue::of_type(TypeId::STRING),
            Node::Int(_) => QcValue::of_type(TypeId::INTEGER),
            Node::Float(_) => QcValue::of_type(TypeId::FLOAT),
        },
        Lookup::Implicit(ValueSpec::Type(t)) => QcValue::of_type(t),
        Lookup::Implicit(ValueSpec::List(_)) => QcValue::OPEN,
        // The feature may become appropriate by unification, or the list
        // is too short; either way this path tells nothing.
        Lookup::NotAppropriate => QcValue::BOT,
    }
}
