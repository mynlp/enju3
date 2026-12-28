//! A mutable workspace of feature structures, for grammar development (tree
//! transformation, derivations and lexical entry extraction) rather than
//! parsing.
//!
//! Nodes are referred to by [`Handle`]s that stay valid across operations; a
//! handle denotes the current node, so after `unify(a, b)` both handles
//! denote the same node.  Unification is monotonic; the non-monotonic
//! operations ([`Workspace::overwrite`],
//! [`Workspace::restrict`], [`Workspace::generalize`]) replace the value of a
//! feature of one node, so that other nodes sharing the old value keep it.
//! A failed operation leaves the workspace as it was, and
//! [`Workspace::undo`] returns to a [`Mark`] (marks nest).
//!
//! # Design
//!
//! The workspace is one long generation of a [`Unifier`] over an empty
//! [`Store`]: every node is a temporary node of the unifier, a handle is an
//! index into a table of [`NodeRef`]s, and the unifier's forwarding pointers
//! are the destructive changes.  A checkpoint is kept active for the
//! workspace's lifetime, so every change of a forwarding pointer is trailed;
//! a mark is a checkpoint, and each operation runs under its own checkpoint
//! and rolls back on failure.  The non-monotonic operations of [`crate::ops`]
//! (replacing a feature of a node by forwarding it to an edited copy) are
//! trailed the same way.
//!
//! This reuses the unifier's handling of appropriateness, type narrowing and
//! typed lists as they are, instead of a second implementation in a
//! separate graph representation, and leaves the unifier and the store (the
//! parser's hot path) unchanged.  The cost is that memory grows with the
//! number of changes until the workspace is dropped (nothing is ever
//! collected), which is fine for one sentence's signs.
//!
//! Stored feature structures (e.g. lexical templates) are copied in with
//! [`Workspace::import`] and out with [`Workspace::export`]; the workspace's
//! own store holds only strings, and cells only transiently while exporting
//! or printing.
//!
//! Goals that a layer above cannot evaluate yet (e.g. a grammar's `append`
//! of two lists of unknown length) can be kept as [`Suspended`] goals of
//! the workspace; they are restored with the rest by [`Workspace::undo`].

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::cell::{Cell, Kind};
use crate::ops::ListView;
use crate::path::{Step, split_feature};
use crate::store::{FsPtr, Node, Store, isomorphic};
use crate::types::{FeatId, TypeId, TypeSystem, ValueSpec};
use crate::unify::{Checkpoint, Clash, NodeRef, Unifier, default_cell};

/// A node of a [`Workspace`]: a slot of its table of handles, and the stamp
/// of the slot's use.  Handles made after a mark become invalid when the
/// workspace returns to the mark: their slots are used again with another
/// stamp, and an old handle is an error ([`WsError::InvalidHandle`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Handle {
    index: u32,
    stamp: u32,
}

impl Handle {
    /// The handle as one number (for bindings), and back.
    pub fn to_bits(self) -> u64 {
        (u64::from(self.stamp) << 32) | u64::from(self.index)
    }

    pub fn from_bits(bits: u64) -> Self {
        Handle {
            index: bits as u32,
            stamp: (bits >> 32) as u32,
        }
    }
}

/// A state of a [`Workspace`] to return to with [`Workspace::undo`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Mark(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WsError {
    /// The handle does not exist (any more).
    InvalidHandle(Handle),
    /// The mark was released or undone past.
    InvalidMark(Mark),
    /// The operation needs a path that ends in a feature.
    NotFeaturePath,
    /// A stored feature structure of another type system.
    OtherTypeSystem,
    IntegerOutOfRange(i64),
    FloatNotFinite,
}

impl std::fmt::Display for WsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WsError::InvalidHandle(h) => write!(f, "invalid handle {}", h.to_bits()),
            WsError::InvalidMark(m) => write!(f, "invalid mark {}", m.0),
            WsError::NotFeaturePath => write!(f, "the path must end in a feature"),
            WsError::OtherTypeSystem => {
                write!(f, "feature structure of another type system")
            }
            WsError::IntegerOutOfRange(v) => write!(f, "integer {v} out of range"),
            WsError::FloatNotFinite => write!(f, "float not finite"),
        }
    }
}

impl std::error::Error for WsError {}

/// The value of an atomic node.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Atom<'a> {
    String(&'a str),
    Int(i64),
    Float(f32),
}

struct MarkEntry {
    mark: Mark,
    cp: Checkpoint,
    handles: usize,
    suspended: Arc<Vec<Suspended>>,
}

/// A goal kept for later evaluation by a layer above the workspace (see
/// [`Workspace::suspended`]): a kind and an origin (e.g. a rule name), both
/// meaningful to that layer, and the nodes of its arguments.  The nodes are
/// the unifier's (the layer works on them in [`Workspace::with_unifier`]);
/// they stay valid, as the workspace's unifier is never reset, and
/// [`Workspace::adopt`] gives them handles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suspended {
    pub kind: u32,
    pub origin: Arc<str>,
    pub args: Vec<NodeRef>,
}

/// A number unique in the process, for the stamps of handles (taken by a
/// workspace when it is made and when it frees slots: handles of other
/// workspaces, or freed, have other stamps until 2^32 are taken) and the
/// marks of a workspace (from a multiple of 2^32 of its own).
static NEXT: AtomicU64 = AtomicU64::new(0);

fn new_stamp() -> u32 {
    NEXT.fetch_add(1, Ordering::Relaxed) as u32
}

/// A mutable set of feature structures over a type system.
pub struct Workspace {
    /// Holds no cells between operations; its symbols are the strings.
    store: Store,
    u: Unifier,
    /// The node and the stamp of each handle's slot.
    handles: Vec<(NodeRef, u32)>,
    /// The stamp of the slots used from now on (a new one when slots are
    /// freed, see `new_stamp`).
    stamp: u32,
    /// Active marks, oldest first (their numbers increase).
    marks: Vec<MarkEntry>,
    /// The number of the next mark: those of a workspace start at a multiple
    /// of 2^32 of its own, so that a mark of another one is invalid.
    next_mark: u64,
    suspended: Arc<Vec<Suspended>>,
    /// Keeps the trail on for the workspace's lifetime.
    _base: Checkpoint,
}

impl Workspace {
    pub fn new(ts: Arc<TypeSystem>) -> Self {
        let store = Store::new(ts);
        let mut u = Unifier::new();
        u.reset(&store);
        let base = u.checkpoint();
        Workspace {
            store,
            u,
            handles: Vec::new(),
            stamp: new_stamp(),
            marks: Vec::new(),
            next_mark: NEXT.fetch_add(1, Ordering::Relaxed) << 32,
            suspended: Arc::default(),
            _base: base,
        }
    }

    pub fn type_system(&self) -> &Arc<TypeSystem> {
        self.store.type_system()
    }

    /// Number of handles made (and still valid).
    pub fn num_handles(&self) -> usize {
        self.handles.len()
    }

    // ---- handles and low-level access ----

    /// The unifier node of a handle.
    pub fn node_ref(&self, h: Handle) -> Result<NodeRef, WsError> {
        match self.handles.get(h.index as usize) {
            Some(&(n, stamp)) if stamp == h.stamp => Ok(n),
            _ => Err(WsError::InvalidHandle(h)),
        }
    }

    /// A new handle of a node made with [`Workspace::with_unifier`].
    pub fn adopt(&mut self, n: NodeRef) -> Handle {
        self.handles.push((n, self.stamp));
        Handle {
            index: self.handles.len() as u32 - 1,
            stamp: self.stamp,
        }
    }

    /// Runs `f` on the workspace's store (for its symbols and type system)
    /// and unifier, to build nodes, e.g. from descriptions.  `f` must not
    /// reset the unifier (a panic: the workspace's nodes would be lost);
    /// strings must be interned with [`Workspace::intern`] first.  Changes
    /// are not undone on failure: wrap the call in [`Workspace::attempt`].
    pub fn with_unifier<R>(&mut self, f: impl FnOnce(&Store, &mut Unifier) -> R) -> R {
        let generation = self.u.generation();
        let r = f(&self.store, &mut self.u);
        assert_eq!(
            self.u.generation(),
            generation,
            "the workspace's unifier was reset"
        );
        r
    }

    /// The symbol of a string.
    pub fn intern(&mut self, s: &str) -> u32 {
        self.store.symbols.intern(s)
    }

    /// The current node of a handle (after following forwarding pointers).
    fn addr(&self, h: Handle) -> Result<u32, WsError> {
        Ok(self.u.deref(&self.store, self.node_ref(h)?.0))
    }

    fn kind(&self, x: u32) -> Kind {
        self.u.cell(&self.store, x).kind()
    }

    /// Runs a unifier operation; on failure, undoes its changes.
    fn try_op(&mut self, f: impl FnOnce(&mut Unifier, &Store) -> bool) -> bool {
        let cp = self.u.checkpoint();
        let ok = f(&mut self.u, &self.store);
        if !ok {
            self.u.rollback(&cp);
        }
        self.u.release(cp);
        ok
    }

    // ---- creating nodes ----

    /// A new node of type `t` (a most general list for `list`).
    pub fn new_node(&mut self, t: TypeId) -> Handle {
        let n = self.u.new_type(t);
        self.adopt(n)
    }

    pub fn new_string(&mut self, s: &str) -> Handle {
        let sym = self.intern(s);
        let n = self.u.new_string(sym);
        self.adopt(n)
    }

    pub fn new_int(&mut self, v: i64) -> Result<Handle, WsError> {
        let n = self.u.new_int(v).ok_or(WsError::IntegerOutOfRange(v))?;
        Ok(self.adopt(n))
    }

    pub fn new_float(&mut self, v: f32) -> Result<Handle, WsError> {
        let n = self.u.new_float(v).ok_or(WsError::FloatNotFinite)?;
        Ok(self.adopt(n))
    }

    /// A copy of the node and everything reachable from it, with the
    /// sharing among them kept and sharing with other nodes cut.
    pub fn copy(&mut self, h: Handle) -> Result<Handle, WsError> {
        let root = self.addr(h)?;
        let ts = self.store.type_system().clone();
        let mut map: FxHashMap<u32, u32> = FxHashMap::default();
        let mut work = Vec::new();
        let r = self.copy_node(&ts, root, &mut map, &mut work);
        while let Some((x, y, n)) = work.pop() {
            for i in 0..n {
                let a = self.u.deref(&self.store, x + 1 + i);
                let b = match map.get(&a) {
                    Some(&b) => b,
                    None => self.copy_node(&ts, a, &mut map, &mut work),
                };
                self.u.put(y + 1 + i, Cell::reference(b));
            }
        }
        Ok(self.adopt(NodeRef(r)))
    }

    /// Allocates the copy of node `x`; its argument slots are filled from
    /// `work` (source, copy, number of slots).
    fn copy_node(
        &mut self,
        ts: &TypeSystem,
        x: u32,
        map: &mut FxHashMap<u32, u32>,
        work: &mut Vec<(u32, u32, u32)>,
    ) -> u32 {
        let c = self.u.cell(&self.store, x);
        let n = c.kind().slot_count(ts);
        let y = self.u.alloc(1 + n as usize);
        self.u.put(y, c);
        map.insert(x, y);
        if n > 0 {
            work.push((x, y, n));
        }
        y
    }

    /// Copies a stored feature structure (e.g. a template) into the
    /// workspace.
    pub fn import(&mut self, store: &Store, fs: FsPtr) -> Result<Handle, WsError> {
        let r = self.import_all(store, &[fs])?[0];
        Ok(self.adopt(r))
    }

    /// Copies several stored feature structures into the workspace together,
    /// keeping the sharing among them, and gives their unifier nodes (see
    /// [`Workspace::adopt`]).
    pub fn import_all(&mut self, store: &Store, roots: &[FsPtr]) -> Result<Vec<NodeRef>, WsError> {
        self.check_types(store)?;
        let mut map: FxHashMap<u32, u32> = FxHashMap::default();
        let mut work: Vec<(FsPtr, u32)> = Vec::new();
        let mut out = Vec::with_capacity(roots.len());
        for &fs in roots {
            let r = match map.get(&store.id(fs).0) {
                Some(&r) => r,
                None => self.import_node(store, fs, &mut map, &mut work),
            };
            self.import_children(store, &mut map, &mut work);
            out.push(NodeRef(r));
        }
        Ok(out)
    }

    fn import_children(
        &mut self,
        store: &Store,
        map: &mut FxHashMap<u32, u32>,
        work: &mut Vec<(FsPtr, u32)>,
    ) {
        while let Some((x, y)) = work.pop() {
            let children: Vec<FsPtr> = match store.node(x) {
                Node::Struct(t) => (0..store.type_system().features(t).len())
                    .map(|i| store.arg(x, i))
                    .collect(),
                Node::List { len, .. } => (0..len)
                    .map(|i| store.list_elem(x, i))
                    .chain([store.list_tail(x)])
                    .collect(),
                _ => unreachable!(),
            };
            for (i, c) in children.into_iter().enumerate() {
                let b = match map.get(&store.id(c).0) {
                    Some(&b) => b,
                    None => self.import_node(store, c, map, work),
                };
                self.u.put(y + 1 + i as u32, Cell::reference(b));
            }
        }
    }

    fn import_node(
        &mut self,
        store: &Store,
        fs: FsPtr,
        map: &mut FxHashMap<u32, u32>,
        work: &mut Vec<(FsPtr, u32)>,
    ) -> u32 {
        let fs = store.id(fs);
        let (c, n) = match store.node(fs) {
            Node::Var(t) => (Cell::var(t), 0),
            Node::Struct(t) => (
                Cell::structure(t),
                store.type_system().features(t).len() as u32,
            ),
            Node::List { elem, len } => (Cell::list(elem, len), len + 1),
            Node::OpenList(e) => (Cell::open_list(e), 0),
            Node::Nil => (Cell::nil(), 0),
            Node::String(s) => (Cell::string(self.intern(store.string(s))), 0),
            Node::Int(i) => (Cell::int(i).unwrap(), 0),
            Node::Float(f) => (Cell::float(f), 0),
        };
        let y = self.u.alloc(1 + n as usize);
        self.u.put(y, c);
        map.insert(fs.0, y);
        if n > 0 {
            work.push((fs, y));
        }
        y
    }

    /// Writes the feature structure of a node to a store (in normal form).
    pub fn export(&mut self, h: Handle, target: &mut Store) -> Result<FsPtr, WsError> {
        self.check_types(target)?;
        let n = self.node_ref(h)?;
        debug_assert!(self.store.is_empty());
        let root = self.u.copy_out(&mut self.store, n);
        let base = target.cells.len() as u32;
        assert!(
            target.cells.len() + self.store.cells.len() <= Store::MAX_LEN,
            "store full: more than {} cells",
            Store::MAX_LEN
        );
        for &c in &self.store.cells {
            let c = match c.kind() {
                Kind::Ref(a) => Cell::reference(a + base),
                Kind::String(s) => Cell::string(target.symbols.intern(self.store.symbols.name(s))),
                _ => c,
            };
            target.cells.push(c);
        }
        self.store.truncate(0);
        Ok(FsPtr(root.0 + base))
    }

    /// Runs `f` on the feature structure of a node written to a temporary
    /// store (e.g. to print it).
    pub fn with_stored<R>(
        &mut self,
        h: Handle,
        f: impl FnOnce(&Store, FsPtr) -> R,
    ) -> Result<R, WsError> {
        let n = self.node_ref(h)?;
        let fs = self.u.copy_out(&mut self.store, n);
        let r = f(&self.store, fs);
        self.store.truncate(0);
        Ok(r)
    }

    fn check_types(&self, store: &Store) -> Result<(), WsError> {
        let (a, b) = (self.store.type_system(), store.type_system());
        if Arc::ptr_eq(a, b) || a.fingerprint() == b.fingerprint() {
            Ok(())
        } else {
            Err(WsError::OtherTypeSystem)
        }
    }

    // ---- paths ----

    /// The node at `path`, expanding nodes, narrowing types and extending
    /// open lists as needed.  `None` (and no change) if the path cannot
    /// exist.
    pub fn get(&mut self, h: Handle, path: &[Step]) -> Result<Option<Handle>, WsError> {
        let n = self.node_ref(h)?;
        let mut r = None;
        self.try_op(|u, s| {
            r = u.path_node(s, n, path);
            r.is_some()
        });
        Ok(r.map(|r| self.adopt(r)))
    }

    /// The node at `path` if it is there, without changing anything: `None`
    /// if the path goes through an unexpanded node or an open list (its
    /// value is then most general) or cannot exist.
    pub fn lookup(&mut self, h: Handle, path: &[Step]) -> Result<Option<Handle>, WsError> {
        let x = self.addr(h)?;
        Ok(self.find(x, path).map(|r| self.adopt(NodeRef(r))))
    }

    fn find(&self, mut x: u32, path: &[Step]) -> Option<u32> {
        let ts = self.store.type_system();
        for &step in path {
            x = match (self.kind(x), step) {
                (Kind::Struct(t), Step::Feat(f)) => x + 1 + ts.slot(t, f)? as u32,
                (Kind::List(..), Step::Elem(mut k)) => loop {
                    match self.kind(x) {
                        Kind::List(_, n) if k < n => break x + 1 + k,
                        Kind::List(_, n) => {
                            k -= n;
                            x = self.u.deref(&self.store, x + 1 + n);
                        }
                        _ => return None,
                    }
                },
                _ => return None,
            };
            x = self.u.deref(&self.store, x);
        }
        Some(x)
    }

    // ---- unification ----

    /// Unifies two nodes.  False (and no change) on failure.
    pub fn unify(&mut self, a: Handle, b: Handle) -> Result<bool, WsError> {
        let (x, y) = (self.node_ref(a)?, self.node_ref(b)?);
        Ok(self.try_op(|u, s| u.unify(s, x, y)))
    }

    /// Unifies the node at `path` (see [`Workspace::get`]) with `value`.
    pub fn unify_path(&mut self, h: Handle, path: &[Step], value: Handle) -> Result<bool, WsError> {
        let (n, v) = (self.node_ref(h)?, self.node_ref(value)?);
        Ok(self.try_op(|u, s| u.path_node(s, n, path).is_some_and(|p| u.unify(s, p, v))))
    }

    /// True if two nodes are unifiable; nothing changes.
    pub fn unifiable(&mut self, a: Handle, b: Handle) -> Result<bool, WsError> {
        let (x, y) = (self.node_ref(a)?, self.node_ref(b)?);
        let cp = self.u.checkpoint();
        let ok = self.u.unify(&self.store, x, y);
        self.u.rollback(&cp);
        self.u.release(cp);
        Ok(ok)
    }

    /// The failures of unifying two nodes, with paths from `a` (root 0) and
    /// `b` (root 1); empty if they are unifiable.  Nothing changes.
    pub fn explain_unify(&mut self, a: Handle, b: Handle) -> Result<Vec<Clash>, WsError> {
        let (x, y) = (self.node_ref(a)?, self.node_ref(b)?);
        let cp = self.u.checkpoint();
        self.u.diagnose(vec![x, y]);
        self.u.unify(&self.store, x, y);
        let clashes = self.u.take_clashes();
        self.u.rollback(&cp);
        self.u.release(cp);
        Ok(clashes)
    }

    // ---- marks ----

    /// Marks the current state.
    pub fn mark(&mut self) -> Mark {
        let mark = Mark(self.next_mark);
        self.next_mark += 1;
        let cp = self.u.checkpoint();
        self.marks.push(MarkEntry {
            mark,
            cp,
            handles: self.handles.len(),
            suspended: self.suspended.clone(),
        });
        mark
    }

    fn mark_index(&self, m: Mark) -> Result<usize, WsError> {
        self.marks
            .binary_search_by_key(&m.0, |e| e.mark.0)
            .map_err(|_| WsError::InvalidMark(m))
    }

    /// Forgets the marks made after the one at `i`.
    fn release_after(&mut self, i: usize) {
        while self.marks.len() > i + 1 {
            let e = self.marks.pop().unwrap();
            self.u.release(e.cp);
        }
    }

    /// Returns to the state of mark `m`, undoing everything since (also the
    /// non-monotonic operations).  The marks made after `m` and the handles
    /// made after `m` become invalid; `m` stays valid.
    pub fn undo(&mut self, m: Mark) -> Result<(), WsError> {
        let i = self.mark_index(m)?;
        self.release_after(i);
        let e = &self.marks[i];
        self.u.rollback(&e.cp);
        if self.handles.len() > e.handles {
            self.handles.truncate(e.handles);
            self.stamp = new_stamp();
        }
        self.suspended = e.suspended.clone();
        Ok(())
    }

    /// Forgets mark `m` and those made after it, keeping the current state.
    pub fn release(&mut self, m: Mark) -> Result<(), WsError> {
        let i = self.mark_index(m)?;
        self.release_after(i);
        let e = self.marks.pop().unwrap();
        self.u.release(e.cp);
        Ok(())
    }

    /// Runs `f`; if it gives `Ok(None)` or an error, undoes all its changes.
    pub fn attempt<T, E>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<Option<T>, E>,
    ) -> Result<Option<T>, E> {
        let m = self.mark();
        let r = f(self);
        if !matches!(r, Ok(Some(_))) {
            // `f` may have undone past `m`; then there is nothing to do.
            let _ = self.undo(m);
        }
        let _ = self.release(m);
        r
    }

    // ---- suspended goals ----

    /// The suspended goals, oldest first.
    pub fn suspended(&self) -> &[Suspended] {
        &self.suspended
    }

    /// Replaces the suspended goals (undone by [`Workspace::undo`] like any
    /// other change).
    pub fn set_suspended(&mut self, goals: Vec<Suspended>) {
        self.suspended = Arc::new(goals);
    }

    // ---- non-monotonic operations ----

    /// Replaces the value at `path` by `value`, in the node that has the
    /// feature only (other nodes sharing the old value keep it).  The path
    /// must end in a feature.  False (and no change)
    /// if the path cannot exist or `value` violates the feature's
    /// constraint.
    pub fn overwrite(&mut self, h: Handle, path: &[Step], value: Handle) -> Result<bool, WsError> {
        let (parent, f) = split_feature(path).ok_or(WsError::NotFeaturePath)?;
        let (n, v) = (self.node_ref(h)?, self.node_ref(value)?);
        Ok(self.try_op(|u, s| {
            u.path_node(s, n, parent)
                .is_some_and(|p| u.replace_feature(s, p, f, Some(v)))
        }))
    }

    /// Replaces the value at `path` by a new node of the feature's
    /// appropriate type.  The path must end in a feature.  If the path is not there (see [`Workspace::lookup`]),
    /// nothing changes.
    pub fn restrict(&mut self, h: Handle, path: &[Step]) -> Result<bool, WsError> {
        let (parent, f) = split_feature(path).ok_or(WsError::NotFeaturePath)?;
        let x = self.addr(h)?;
        let Some(p) = self.find(x, parent) else {
            return Ok(true);
        };
        if self.find(p, &path[parent.len()..]).is_none() {
            return Ok(true);
        }
        Ok(self.try_op(|u, s| u.replace_feature(s, NodeRef(p), f, None)))
    }

    /// Replaces the value at `path` by a new node of type `t` (unified with
    /// the feature's appropriate type) whose features are shared with those
    /// of the old value.  The path must end in a feature.  False (and no
    /// change) if the path cannot exist or the old value lacks a feature of
    /// the new node.
    pub fn generalize(&mut self, h: Handle, path: &[Step], t: TypeId) -> Result<bool, WsError> {
        let (parent, f) = split_feature(path).ok_or(WsError::NotFeaturePath)?;
        let n = self.node_ref(h)?;
        Ok(self.try_op(|u, s| {
            let ts = s.type_system();
            let Some(p) = u.path_node(s, n, parent) else {
                return false;
            };
            let Some(old) = u.feature(s, p, f) else {
                return false;
            };
            let new = u.new_type(t);
            if !u.replace_feature(s, p, f, Some(new)) {
                return false;
            }
            let (Kind::Var(nt) | Kind::Struct(nt)) = u.cell(s, u.deref(s, new.0)).kind() else {
                return true;
            };
            let ot = match u.cell(s, u.deref(s, old.0)).kind() {
                Kind::Var(ot) | Kind::Struct(ot) => ot,
                _ => return ts.features(nt).is_empty(),
            };
            ts.features(nt).iter().all(|&(g, _)| {
                ts.slot(ot, g).is_some()
                    && match (u.feature(s, new, g), u.feature(s, old, g)) {
                        (Some(a), Some(b)) => u.unify(s, a, b),
                        _ => false,
                    }
            })
        }))
    }

    // ---- tests and values ----

    /// The type of the node; lists have type `list` and atoms their data
    /// type.
    pub fn type_of(&self, h: Handle) -> Result<TypeId, WsError> {
        Ok(self.kind(self.addr(h)?).type_id())
    }

    /// The value of a string, integer or float node.
    pub fn atom(&self, h: Handle) -> Result<Option<Atom<'_>>, WsError> {
        Ok(match self.kind(self.addr(h)?) {
            Kind::String(s) => Some(Atom::String(self.store.symbols.name(s))),
            Kind::Int(i) => Some(Atom::Int(i)),
            Kind::Float(f) => Some(Atom::Float(f)),
            _ => None,
        })
    }

    /// The features of a node and their values, in the order of its type's
    /// features; none for a node not expanded (its features then have
    /// their most general values: see [`Workspace::get`]), a list or an
    /// atom.  Nothing changes.
    pub fn features(&mut self, h: Handle) -> Result<Vec<(FeatId, Handle)>, WsError> {
        let x = self.addr(h)?;
        let Kind::Struct(t) = self.kind(x) else {
            return Ok(Vec::new());
        };
        let ts = self.store.type_system().clone();
        Ok(ts
            .features(t)
            .iter()
            .map(|&(f, _)| {
                let slot = ts.slot(t, f).expect("a feature of the type") as u32;
                let n = self.u.deref(&self.store, x + 1 + slot);
                (f, self.adopt(NodeRef(n)))
            })
            .collect())
    }

    /// The elements of a list node and its tail if the list is open (an
    /// open list or a most general node); `None` if the node is not a list.
    #[allow(clippy::type_complexity)]
    pub fn list_items(
        &mut self,
        h: Handle,
    ) -> Result<Option<(Vec<Handle>, Option<Handle>)>, WsError> {
        let n = self.node_ref(h)?;
        Ok(match self.u.list_view(&self.store, n) {
            None => None,
            Some(ListView::Closed(elems)) => Some((self.adopt_all(&elems), None)),
            Some(ListView::Open(elems, tail)) => {
                let elems = self.adopt_all(&elems);
                Some((elems, Some(self.adopt(tail))))
            }
        })
    }

    fn adopt_all(&mut self, nodes: &[NodeRef]) -> Vec<Handle> {
        nodes.iter().map(|&n| self.adopt(n)).collect()
    }

    /// True if both handles denote the same node.
    pub fn identical(&self, a: Handle, b: Handle) -> Result<bool, WsError> {
        Ok(self.addr(a)? == self.addr(b)?)
    }

    /// Structural equality of the feature structures of two nodes,
    /// including the sharing within each.  An unexpanded node equals an
    /// expanded one whose features are all unshared and most general.
    pub fn equivalent(&self, a: Handle, b: Handle) -> Result<bool, WsError> {
        let (x, y) = (self.addr(a)?, self.addr(b)?);
        let mut ga = Graph::new(self, x);
        let mut gb = Graph::new(self, y);
        Ok(isomorphic(x, y, |x, y, pairs| {
            match (ga.view(self, x), gb.view(self, y)) {
                (View::Struct(s, xs), View::Struct(t, ys)) if s == t => {
                    pairs.extend(xs.into_iter().zip(ys));
                }
                (View::List(xs, xt), View::List(ys, yt)) if xs.len() == ys.len() => {
                    pairs.extend(xs.into_iter().zip(ys));
                    pairs.push((xt, yt));
                }
                (View::Atom(Kind::Float(f)), View::Atom(Kind::Float(g))) => {
                    return f.to_bits() == g.to_bits();
                }
                (View::Atom(k), View::Atom(l)) if k == l => {}
                _ => return false,
            }
            true
        }))
    }
}

/// A node as compared by [`Workspace::equivalent`].
enum View {
    /// An expanded node with its arguments.
    Struct(TypeId, Vec<u32>),
    /// The elements of a list (over unshared tails) and its tail.
    List(Vec<u32>, u32),
    /// Any other node (an unexpanded node, also an expanded one with only
    /// default arguments, as `Var`).
    Atom(Kind),
}

/// In-degrees of the nodes reachable from a root, and which of them are
/// unshared and most general for their feature's constraint.
struct Graph {
    deg: FxHashMap<u32, u32>,
    default: FxHashMap<u32, bool>,
}

impl Graph {
    fn new(ws: &Workspace, root: u32) -> Graph {
        let mut deg: FxHashMap<u32, u32> = FxHashMap::default();
        deg.insert(root, 1);
        let mut stack = vec![root];
        while let Some(x) = stack.pop() {
            for c in ws.children(x) {
                let d = deg.entry(c).or_insert(0);
                *d += 1;
                if *d == 1 {
                    stack.push(c);
                }
            }
        }
        Graph {
            deg,
            default: FxHashMap::default(),
        }
    }

    /// True if `x` is unshared and carries no more information than the
    /// constraint `spec` (its implicit value).
    fn is_default(&mut self, ws: &Workspace, x: u32, spec: ValueSpec) -> bool {
        if self.deg[&x] != 1 {
            return false;
        }
        if let Some(&d) = self.default.get(&x) {
            return d;
        }
        let d = match ws.kind(x) {
            Kind::Struct(t) => spec == ValueSpec::Type(t) && self.collapses(ws, x, t),
            _ => ws.u.cell(&ws.store, x) == default_cell(spec),
        };
        self.default.insert(x, d);
        d
    }

    /// True if all arguments of the expanded node `x` of type `t` are
    /// unshared and most general.
    fn collapses(&mut self, ws: &Workspace, x: u32, t: TypeId) -> bool {
        let ts = ws.store.type_system();
        ts.features(t).iter().enumerate().all(|(i, &(_, spec))| {
            let a = ws.u.deref(&ws.store, x + 1 + i as u32);
            self.is_default(ws, a, spec)
        })
    }

    fn view(&mut self, ws: &Workspace, x: u32) -> View {
        let ts = ws.store.type_system();
        match ws.kind(x) {
            Kind::Struct(t) if self.collapses(ws, x, t) => View::Atom(Kind::Var(t)),
            Kind::Struct(t) => View::Struct(
                t,
                (0..ts.features(t).len() as u32)
                    .map(|i| ws.u.deref(&ws.store, x + 1 + i))
                    .collect(),
            ),
            Kind::List(_, n) => {
                let (mut cur, mut len) = (x, n);
                let mut elems = Vec::new();
                loop {
                    elems.extend((0..len).map(|i| ws.u.deref(&ws.store, cur + 1 + i)));
                    let tl = ws.u.deref(&ws.store, cur + 1 + len);
                    match ws.kind(tl) {
                        Kind::List(_, m) if self.deg[&tl] == 1 => (cur, len) = (tl, m),
                        _ => return View::List(elems, tl),
                    }
                }
            }
            k => View::Atom(k),
        }
    }
}

impl Workspace {
    /// The (dereferenced) argument or element nodes of a node.
    fn children(&self, x: u32) -> impl Iterator<Item = u32> + '_ {
        let n = self.kind(x).slot_count(self.store.type_system());
        (0..n).map(move |i| self.u.deref(&self.store, x + 1 + i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{TypeDecl, TypeSystemBuilder, ValueRef};

    fn ws() -> Workspace {
        let decl = |name: &str, parent: &str, feats: &[(&str, &str)]| TypeDecl {
            name: name.into(),
            parents: vec![parent.into()],
            features: feats
                .iter()
                .map(|&(f, v)| (f.into(), ValueRef::Type(v.into())))
                .collect(),
            line: 0,
        };
        let mut b = TypeSystemBuilder::new();
        b.add(decl("a", "bot", &[]))
            .add(decl("b", "a", &[]))
            .add(decl("c", "a", &[]))
            .add(decl("s", "bot", &[("F", "a"), ("G", "a")]));
        Workspace::new(Arc::new(b.build().unwrap()))
    }

    #[test]
    fn failure_and_undo_restore_the_state() {
        let mut ws = ws();
        let ts = ws.type_system().clone();
        let t = |n| ts.type_id(n).unwrap();
        let (f, g) = (
            [Step::Feat(ts.feat_id("F").unwrap())],
            [Step::Feat(ts.feat_id("G").unwrap())],
        );
        let s = ws.new_node(t("s"));
        let fv = ws.get(s, &f).unwrap().unwrap();
        let gv = ws.get(s, &g).unwrap().unwrap();
        let m = ws.mark();
        assert!(ws.unify(fv, gv).unwrap());
        assert!(ws.identical(fv, gv).unwrap());
        let b = ws.new_node(t("b"));
        let c = ws.new_node(t("c"));
        assert!(ws.unify(fv, b).unwrap());
        assert!(!ws.unify(gv, c).unwrap());
        assert_eq!(ws.type_of(gv).unwrap(), t("b"));
        assert_eq!(ws.type_of(c).unwrap(), t("c"));
        ws.undo(m).unwrap();
        assert!(!ws.identical(fv, gv).unwrap());
        assert_eq!(ws.type_of(fv).unwrap(), t("a"));
        assert_eq!(ws.node_ref(b), Err(WsError::InvalidHandle(b)));
        // the slot of b used again: b is still invalid
        let d = ws.new_node(t("c"));
        assert_eq!(ws.node_ref(b), Err(WsError::InvalidHandle(b)));
        assert_eq!(ws.type_of(d).unwrap(), t("c"));
        assert_eq!(Handle::from_bits(d.to_bits()), d);
        ws.undo(m).unwrap();
        ws.release(m).unwrap();
        assert_eq!(ws.undo(m), Err(WsError::InvalidMark(m)));
    }

    #[test]
    fn features_are_the_arcs_of_expanded_nodes() {
        let mut ws = ws();
        let ts = ws.type_system().clone();
        let t = |n| ts.type_id(n).unwrap();
        let s = ws.new_node(t("s"));
        assert_eq!(ws.features(s).unwrap(), vec![]); // not expanded
        let fv = ws
            .get(s, &[Step::Feat(ts.feat_id("F").unwrap())])
            .unwrap()
            .unwrap();
        let b = ws.new_node(t("b"));
        assert!(ws.unify(fv, b).unwrap());
        let fs = ws.features(s).unwrap();
        let names: Vec<&str> = fs.iter().map(|&(f, _)| ts.feat_name(f)).collect();
        assert_eq!(names, ["F", "G"]);
        assert!(ws.identical(fs[0].1, fv).unwrap());
        assert_eq!(ws.type_of(fs[1].1).unwrap(), t("a"));
        assert_eq!(ws.features(b).unwrap(), vec![]);
    }
}
