//! Append-only storage of feature structures.
//!
//! Feature structures in a [`Store`] are never modified; new ones are added
//! by [`crate::Unifier::copy_out`].  Every stored structure is in normal
//! form (a list continued by a list node is one list; an expanded node
//! whose arguments are all defaults and unshared is unexpanded), so
//! structural equality can be decided by a simultaneous walk.
//!
//! The form is not unique in three cases, in which two stored structures
//! that describe the same feature structure differ ([`Store::equivalent`]
//! and the comparison of cells say they are not the same; unification is
//! not affected): an expanded node stays expanded when an argument of it is
//! an expanded node that is itself written unexpanded; a closed list keeps
//! the element type it was given (`list(a) & [b]` and `[b]`); and lists
//! that share a tail may be cut at different places.

use std::ops::Range;
use std::sync::Arc;

use std::hash::Hasher;

use rustc_hash::{FxHashMap, FxHasher};

use crate::cell::{Cell, Kind};
use crate::path::Step;
use crate::types::{TypeId, TypeSystem, ValueSpec};

/// A pointer to a stored node: its address in a [`Store`].  A stored
/// feature structure is given by the pointer to its root.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct FsPtr(pub u32);

/// Read-only view of a stored node.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Node {
    /// Node of the type with all features at their most general values.
    Var(TypeId),
    /// Node of the type with expanded features; see [`Store::arg`].
    Struct(TypeId),
    /// List with element type and `len` explicit elements followed by a
    /// tail; see [`Store::list_elem`] and [`Store::list_tail`].
    List {
        elem: TypeId,
        len: u32,
    },
    /// List of unknown length with element type.
    OpenList(TypeId),
    Nil,
    String(u32),
    Int(i64),
    Float(f32),
}

/// Result of looking up a feature.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Lookup {
    /// The value is a stored node.
    Node(FsPtr),
    /// The node is not expanded; the value is the most general one allowed.
    Implicit(ValueSpec),
    /// The feature is not appropriate for the node.
    NotAppropriate,
}

/// Interned strings.
#[derive(Clone, Default, Debug)]
pub struct Symbols {
    names: Vec<String>,
    ids: FxHashMap<String, u32>,
}

impl Symbols {
    pub fn intern(&mut self, s: &str) -> u32 {
        if let Some(&id) = self.ids.get(s) {
            return id;
        }
        let id = self.names.len() as u32;
        self.names.push(s.to_string());
        self.ids.insert(s.to_string(), id);
        id
    }

    /// The id of an interned string.
    pub fn id(&self, s: &str) -> Option<u32> {
        self.ids.get(s).copied()
    }

    pub fn name(&self, id: u32) -> &str {
        &self.names[id as usize]
    }

    /// All strings, indexed by symbol id.
    pub fn names(&self) -> &[String] {
        &self.names
    }
}

/// Cloning a store is cheap enough to give each thread its own copy of a
/// grammar.
#[derive(Clone)]
pub struct Store {
    ts: Arc<TypeSystem>,
    pub(crate) cells: Vec<Cell>,
    pub symbols: Symbols,
}

impl Store {
    /// Maximum number of cells.  The addresses of stored cells are below
    /// 2^31 - 1: an address with the top bit set denotes a temporary node of
    /// the unifier, and 2^31 - 1 is the unifier's mark of a node not yet
    /// copied (see unify.rs).
    pub const MAX_LEN: usize = (1 << 31) - 1;
    /// Bytes of a cell.
    pub const CELL_BYTES: usize = size_of::<Cell>();

    pub fn new(ts: Arc<TypeSystem>) -> Self {
        Store {
            ts,
            cells: Vec::new(),
            symbols: Symbols::default(),
        }
    }

    pub fn type_system(&self) -> &Arc<TypeSystem> {
        &self.ts
    }

    /// Number of cells in use.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    #[inline]
    pub(crate) fn cell(&self, addr: u32) -> Cell {
        self.cells[addr as usize]
    }

    #[inline]
    fn deref(&self, mut addr: u32) -> u32 {
        while let Kind::Ref(a) = self.cell(addr).kind() {
            addr = a;
        }
        addr
    }

    pub fn node(&self, fs: FsPtr) -> Node {
        match self.cell(self.deref(fs.0)).kind() {
            Kind::Var(t) => Node::Var(t),
            Kind::Struct(t) => Node::Struct(t),
            Kind::List(elem, len) => Node::List { elem, len },
            Kind::OpenList(e) => Node::OpenList(e),
            Kind::Nil => Node::Nil,
            Kind::String(s) => Node::String(s),
            Kind::Int(i) => Node::Int(i),
            Kind::Float(f) => Node::Float(f),
            Kind::Ref(_) => unreachable!(),
        }
    }

    /// Identity of the node (the address after following references).
    pub fn id(&self, fs: FsPtr) -> FsPtr {
        FsPtr(self.deref(fs.0))
    }

    /// True if the node is the most general value allowed by `spec` (an
    /// unexpanded node of the type, or an open list of the element type):
    /// the value a feature with that constraint has implicitly.
    pub fn is_default(&self, fs: FsPtr, spec: ValueSpec) -> bool {
        match (self.cell(self.deref(fs.0)).kind(), spec) {
            (Kind::Var(t), ValueSpec::Type(s)) | (Kind::OpenList(t), ValueSpec::List(s)) => t == s,
            _ => false,
        }
    }

    /// Type of the node; lists have type `list` and atoms their data type.
    pub fn type_of(&self, fs: FsPtr) -> TypeId {
        self.cell(self.deref(fs.0)).kind().type_id()
    }

    /// The `i`-th argument of a [`Node::Struct`].
    pub fn arg(&self, fs: FsPtr, i: usize) -> FsPtr {
        let a = self.deref(fs.0);
        debug_assert!(matches!(self.cell(a).kind(), Kind::Struct(_)));
        FsPtr(self.deref(a + 1 + i as u32))
    }

    /// The `i`-th element of a [`Node::List`].
    pub fn list_elem(&self, fs: FsPtr, i: u32) -> FsPtr {
        let a = self.deref(fs.0);
        debug_assert!(matches!(self.cell(a).kind(), Kind::List(_, n) if i < n));
        FsPtr(self.deref(a + 1 + i))
    }

    /// The tail of a [`Node::List`] (a `Nil`, `OpenList` or `List` node).
    /// Panics if the node is not a `List`.
    pub fn list_tail(&self, fs: FsPtr) -> FsPtr {
        let a = self.deref(fs.0);
        match self.cell(a).kind() {
            Kind::List(_, n) => FsPtr(self.deref(a + 1 + n)),
            _ => panic!("not a list cons node"),
        }
    }

    /// The elements of a list, through its tails while they are `List`
    /// nodes (none for `[]`, an open list or a node that is not a list).
    pub fn list_items(&self, fs: FsPtr) -> Vec<FsPtr> {
        let mut out = Vec::new();
        let mut cur = fs;
        while let Node::List { len, .. } = self.node(cur) {
            out.extend((0..len).map(|i| self.list_elem(cur, i)));
            cur = self.list_tail(cur);
        }
        out
    }

    /// Value of feature `f` of the node.
    pub fn feature(&self, fs: FsPtr, f: crate::FeatId) -> Lookup {
        let a = self.deref(fs.0);
        match self.cell(a).kind() {
            Kind::Struct(t) => match self.ts.slot(t, f) {
                Some(i) => Lookup::Node(FsPtr(self.deref(a + 1 + i as u32))),
                None => Lookup::NotAppropriate,
            },
            Kind::Var(t) => match self.ts.value_spec(t, f) {
                Some(spec) => Lookup::Implicit(spec),
                None => Lookup::NotAppropriate,
            },
            _ => Lookup::NotAppropriate,
        }
    }

    /// Follows a path of features.
    pub fn follow(&self, fs: FsPtr, path: &[crate::FeatId]) -> Lookup {
        let steps: Vec<Step> = path.iter().map(|&f| Step::Feat(f)).collect();
        self.follow_path(fs, &steps)
    }

    /// Follows a path of features and list positions.  Positions beyond the
    /// explicit elements of a list continue into its tail; an element of an
    /// open list is implicit.
    pub fn follow_path(&self, fs: FsPtr, path: &[Step]) -> Lookup {
        let mut cur = fs;
        for (i, &step) in path.iter().enumerate() {
            let next = match step {
                Step::Feat(f) => self.feature(cur, f),
                Step::Elem(k) => self.elem(cur, k),
            };
            match next {
                Lookup::Node(n) => cur = n,
                Lookup::Implicit(spec) => return self.follow_implicit(spec, &path[i + 1..]),
                Lookup::NotAppropriate => return Lookup::NotAppropriate,
            }
        }
        Lookup::Node(cur)
    }

    /// The `k`-th element of a list node.
    fn elem(&self, fs: FsPtr, mut k: u32) -> Lookup {
        let mut cur = self.deref(fs.0);
        loop {
            match self.cell(cur).kind() {
                Kind::List(_, n) if k < n => return Lookup::Node(FsPtr(self.deref(cur + 1 + k))),
                Kind::List(_, n) => {
                    k -= n;
                    cur = self.deref(cur + 1 + n);
                }
                Kind::OpenList(e) => return Lookup::Implicit(ValueSpec::of_type(e)),
                _ => return Lookup::NotAppropriate,
            }
        }
    }

    /// Follows a path from an implicit (most general) value.
    fn follow_implicit(&self, mut spec: ValueSpec, path: &[Step]) -> Lookup {
        for &step in path {
            spec = match (spec, step) {
                (ValueSpec::List(e), Step::Elem(_)) => ValueSpec::of_type(e),
                (ValueSpec::Type(t), Step::Feat(f)) => match self.ts.value_spec(t, f) {
                    Some(s) => s,
                    None => return Lookup::NotAppropriate,
                },
                _ => return Lookup::NotAppropriate,
            };
        }
        Lookup::Implicit(spec)
    }

    /// The string of a [`Node::String`].
    pub fn string(&self, sym: u32) -> &str {
        self.symbols.name(sym)
    }

    /// Structural equality (isomorphism respecting structure sharing).
    pub fn equivalent(&self, a: FsPtr, b: FsPtr) -> bool {
        self.equivalent_in(a, self, b)
    }

    /// Structural equality with a feature structure in another store over
    /// the same type system.  Strings are compared by content.
    pub fn equivalent_in(&self, a: FsPtr, other: &Store, b: FsPtr) -> bool {
        isomorphic(self.deref(a.0), other.deref(b.0), |x, y, pairs| {
            let (k, l) = (self.cell(x).kind(), other.cell(y).kind());
            let args =
                |n: u32| (0..n).map(move |i| (self.deref(x + 1 + i), other.deref(y + 1 + i)));
            match (k, l) {
                (Kind::Struct(t), Kind::Struct(u)) if t == u => {
                    pairs.extend(args(k.slot_count(&self.ts)))
                }
                (Kind::List(e, n), Kind::List(f, m)) if e == f && n == m => {
                    pairs.extend(args(k.slot_count(&self.ts)))
                }
                (Kind::String(s), Kind::String(t)) => {
                    return self.symbols.name(s) == other.symbols.name(t);
                }
                (Kind::Float(f), Kind::Float(g)) => return f.to_bits() == g.to_bits(),
                _ => return k == l && !matches!(k, Kind::Struct(_) | Kind::List(..)),
            }
            true
        })
    }

    /// Number of references to each node reachable from `root` (the root
    /// counts one).  Used to find shared nodes.
    pub fn in_degrees(&self, root: FsPtr) -> FxHashMap<u32, u32> {
        self.in_degrees_of(&[root])
    }

    /// As [`Self::in_degrees`] for the nodes reachable from any of `roots`
    /// (a node reachable from several roots is counted once per reference).
    pub fn in_degrees_of(&self, roots: &[FsPtr]) -> FxHashMap<u32, u32> {
        let mut deg: FxHashMap<u32, u32> = FxHashMap::default();
        let mut stack = Vec::new();
        for r in roots {
            let x = self.deref(r.0);
            let d = deg.entry(x).or_insert(0);
            *d += 1;
            if *d == 1 {
                stack.push(x);
            }
        }
        while let Some(x) = stack.pop() {
            let (start, n) = (x + 1, self.cell(x).kind().slot_count(&self.ts));
            for i in 0..n {
                let c = self.deref(start + i);
                let d = deg.entry(c).or_insert(0);
                *d += 1;
                if *d == 1 {
                    stack.push(c);
                }
            }
        }
        deg
    }

    /// Nodes reachable from `root` that are referred to more than once.
    pub fn shared_nodes(&self, root: FsPtr) -> Vec<FsPtr> {
        let mut v: Vec<FsPtr> = self
            .in_degrees(root)
            .into_iter()
            .filter(|&(_, d)| d > 1)
            .map(|(a, _)| FsPtr(a))
            .collect();
        v.sort_by_key(|f| f.0);
        v
    }

    /// Hash of the structure: equivalent feature structures (also in
    /// different stores) have the same hash.
    pub fn hash_fs(&self, root: FsPtr) -> u64 {
        let mut h = FxHasher::default();
        let mut visited: FxHashMap<u32, u32> = FxHashMap::default();
        let mut stack = vec![self.deref(root.0)];
        while let Some(x) = stack.pop() {
            if let Some(&i) = visited.get(&x) {
                h.write_u8(0xFF);
                h.write_u32(i);
                continue;
            }
            visited.insert(x, visited.len() as u32);
            let c = self.cell(x);
            match c.kind() {
                Kind::String(s) => {
                    h.write_u8(0xFE);
                    h.write(self.symbols.name(s).as_bytes());
                }
                _ => h.write_u64(c.raw()),
            }
            let (start, n) = (x + 1, c.kind().slot_count(&self.ts));
            for i in (0..n).rev() {
                stack.push(self.deref(start + i));
            }
        }
        h.finish()
    }

    /// Hash of the cells `cells` of one feature structure written by
    /// [`crate::Unifier::copy_out`] (from its root to the end of what it
    /// wrote).  `copy_out` writes the nodes in depth-first order and refers
    /// to shared ones, so equivalent structures are the same cells up to
    /// their position: references are hashed relative to the start.
    pub fn hash_cells(&self, cells: Range<u32>) -> u64 {
        let mut h = FxHasher::default();
        let base = (cells.start as u64) << 4;
        for c in &self.cells[cells.start as usize..cells.end as usize] {
            h.write_u64(if c.is_ref() { c.raw() - base } else { c.raw() });
        }
        h.finish()
    }

    /// True if two feature structures written by
    /// [`crate::Unifier::copy_out`] (see [`Store::hash_cells`]) are the
    /// same cells up to their position, i.e. equivalent.
    pub fn same_cells(&self, a: Range<u32>, b: Range<u32>) -> bool {
        if a.len() != b.len() {
            return false;
        }
        let (ba, bb) = ((a.start as u64) << 4, (b.start as u64) << 4);
        let xs = &self.cells[a.start as usize..a.end as usize];
        let ys = &self.cells[b.start as usize..b.end as usize];
        xs.iter().zip(ys).all(|(x, y)| {
            if x.is_ref() {
                y.is_ref() && x.raw() - ba == y.raw() - bb
            } else {
                x.raw() == y.raw()
            }
        })
    }

    /// Discards the cells from `len` on.  Feature structures stored after
    /// the store had `len` cells become invalid.
    pub fn truncate(&mut self, len: usize) {
        self.cells.truncate(len);
    }
}

/// Whether two graphs are the same from the nodes `a` and `b`, with the
/// same sharing: `step(x, y, pairs)` compares the contents of two nodes put
/// in correspondence (false if they differ) and adds the pairs of their
/// children.
pub(crate) fn isomorphic(
    a: u32,
    b: u32,
    mut step: impl FnMut(u32, u32, &mut Vec<(u32, u32)>) -> bool,
) -> bool {
    let mut fwd: FxHashMap<u32, u32> = FxHashMap::default();
    let mut bwd: FxHashMap<u32, u32> = FxHashMap::default();
    let mut stack = vec![(a, b)];
    while let Some((x, y)) = stack.pop() {
        match (fwd.get(&x), bwd.get(&y)) {
            (Some(&y2), Some(&x2)) if y2 == y && x2 == x => continue,
            (None, None) => {
                fwd.insert(x, y);
                bwd.insert(y, x);
            }
            _ => return false,
        }
        if !step(x, y, &mut stack) {
            return false;
        }
    }
    true
}
