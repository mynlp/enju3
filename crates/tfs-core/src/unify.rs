//! Quasi-destructive unification (Tomabechi 1991) with generation counters.
//!
//! Stored feature structures are never modified.  During one *generation*
//! (from [`Unifier::reset`] to the next reset) the unifier records
//!
//! - forwarding pointers of nodes, valid only in the current generation, and
//! - temporary nodes (new feature structure nodes and list suffixes).
//!
//! A failed unification leaves the generation in an unspecified state; the
//! caller simply resets, which invalidates everything in O(1).  A successful
//! result is made permanent by [`Unifier::copy_out`], which writes it to the
//! store in normal form:
//!
//! - a `Struct` node whose arguments are all unshared, most general values is
//!   written as a `Var` node, and
//! - an unshared list tail that is itself a list header is merged into the
//!   preceding list header.
//!
//! Within a generation, [`Unifier::checkpoint`] and [`Unifier::rollback`]
//! allow trying alternatives (used to evaluate disjunctions): while a
//! checkpoint is active, changes of forwarding pointers are recorded on a
//! trail so that they can be undone.
//!
//! For grammar development, [`Unifier::diagnose`] makes the unifier record
//! each failure (a [`Clash`]: the two values and a path to them from given
//! roots) until [`Unifier::take_clashes`].

use std::collections::VecDeque;

use rustc_hash::FxHashSet;

use crate::cell::{Cell, Kind};
use crate::path::Step;
use crate::store::{FsPtr, Store};
use crate::types::{FeatId, TypeId, TypeSystem, ValueSpec};

/// Temporary nodes have addresses with this bit set (stored ones are below
/// `Store::MAX_LEN`).
const TEMP: u32 = 1 << 31;
const NONE: u32 = u32::MAX;

/// A node during unification: either a stored node or a temporary one.
/// Valid until the next [`Unifier::reset`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct NodeRef(pub(crate) u32);

impl From<FsPtr> for NodeRef {
    fn from(fs: FsPtr) -> Self {
        NodeRef(fs.0)
    }
}

/// A temporary node reached while copying out: `stamp` is the copy's;
/// `copied` holds `SHARED` if the node is reached more than once and its
/// address in the output (`NOT_COPIED` until written).
#[derive(Clone, Copy, Default)]
struct Seen {
    stamp: u32,
    copied: u32,
}

/// The flag of a node reached more than once while copying out.
const SHARED: u32 = 1 << 31;
/// The output address of a node not yet written while copying out (not an
/// address: `Store::MAX_LEN`).
const NOT_COPIED: u32 = !SHARED;
const _: () = assert!(NOT_COPIED as usize == Store::MAX_LEN);

/// The state of a stored node in the unifier.  In the current generation (`generation` even)
/// `forward` is the node's forwarding pointer.  While copying out, a node
/// reached by the copy is the end of its forwarding chain, so its state is
/// free and holds what the copy knows of it: `generation` is the copy's
/// stamp (odd, never a generation) and `forward` holds `SHARED` and the
/// output address (`NOT_COPIED` until written).
#[derive(Clone, Copy, Default)]
struct NodeState {
    generation: u32,
    forward: u32,
}

/// Most general node allowed by a value constraint.
#[inline]
pub(crate) fn default_cell(spec: ValueSpec) -> Cell {
    match spec {
        ValueSpec::Type(t) => {
            debug_assert!(t != TypeId::LIST, "not ValueSpec::of_type");
            Cell::var(t)
        }
        ValueSpec::List(e) => Cell::open_list(e),
    }
}

/// A set of features whose values are dropped when copying out (e.g. CONT,
/// DTRS and PHON while parsing).
#[derive(Clone, Debug)]
pub struct Restrictor {
    removed: Vec<bool>,
}

impl Restrictor {
    pub fn new(ts: &TypeSystem, features: &[FeatId]) -> Self {
        let mut removed = vec![false; ts.num_features()];
        for f in features {
            removed[f.index()] = true;
        }
        Restrictor { removed }
    }

    #[inline]
    pub fn removes(&self, f: FeatId) -> bool {
        self.removed[f.index()]
    }
}

/// Per-thread unification workspace.
///
/// Work is done in generations: [`Unifier::reset`] starts one over a
/// [`Store`]; [`Unifier::unify`], [`Unifier::feature`], the `new_*`
/// methods and the operations of [`crate::ops`] build and change temporary
/// nodes, referred to by [`NodeRef`]s valid until the next reset; and
/// [`Unifier::copy_out`] stores a result.  The operations on whole stored
/// feature structures, each in a generation of its own, are the functions
/// of [`crate::fs`].
#[derive(Default)]
pub struct Unifier {
    generation: u32,
    /// The states of stored nodes, indexed by address.
    states: Vec<NodeState>,
    temp: Vec<Cell>,
    temp_forward: Vec<u32>,
    stack: Vec<(u32, u32)>,
    /// The temporary suffixes of lists made by the current unification:
    /// (list, from, suffix); reused, so that cyclic lists of different
    /// lengths unify in finite time.
    suffixes: Vec<(u32, u32, u32)>,
    /// While copying out: what is known of each temporary node reached (by
    /// index, valid if stamped with `copy_stamp`); stored nodes have it in
    /// their states.
    seen_temp: Vec<Seen>,
    /// The stamp of the current (or last) copy: odd.
    copy_stamp: u32,
    copy_stack: Vec<u32>,
    copy_elems: Vec<u32>,
    work: Vec<(u32, u32)>,
    /// Old states of changed nodes, while checkpoints are active.
    trail: Vec<(u32, NodeState)>,
    checkpoints: u32,
    /// While diagnosing: the roots and the failures recorded.
    diagnosis: Option<Box<Diagnosis>>,
}

/// The roots of the paths of the failures recorded, and the failures.
struct Diagnosis {
    roots: Vec<NodeRef>,
    clashes: Vec<Clash>,
}

/// The failures recorded while diagnosing at most (the same failure once).
const MAX_CLASHES: usize = 100;

/// A unification failure recorded while diagnosing: the two values that
/// could not be unified, and the shortest path to them from one of the
/// roots (`None` if they cannot be reached from the roots).  A path ending
/// at a list may stand for one of its tails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clash {
    pub at: Option<(usize, Vec<Step>)>,
    pub left: String,
    pub right: String,
}

/// A point in a generation to which the unifier can return.
#[derive(Debug)]
pub struct Checkpoint {
    trail: usize,
    temp: usize,
}

impl Unifier {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a new generation, discarding all temporary state.  Must be
    /// called before working on `store` and after any failure.
    pub fn reset(&mut self, store: &Store) {
        // Generations are even (copies are stamped with odd numbers).
        self.generation = self.generation.wrapping_add(2) & !1;
        if self.generation == 0 {
            self.states.fill(NodeState::default());
            self.generation = 2;
        }
        if self.states.len() < store.len() {
            self.states.resize(store.len(), NodeState::default());
        }
        self.temp.clear();
        self.temp_forward.clear();
        self.stack.clear();
        self.suffixes.clear();
        self.trail.clear();
        self.checkpoints = 0;
    }

    /// The current generation (changed by each reset).
    pub(crate) fn generation(&self) -> u32 {
        self.generation
    }

    /// Marks the current state.  Until the matching [`Unifier::release`],
    /// the state can be restored with [`Unifier::rollback`].
    pub fn checkpoint(&mut self) -> Checkpoint {
        self.checkpoints += 1;
        Checkpoint {
            trail: self.trail.len(),
            temp: self.temp.len(),
        }
    }

    /// Undoes everything done since `cp` was made.  `cp` stays active.
    pub fn rollback(&mut self, cp: &Checkpoint) {
        while self.trail.len() > cp.trail {
            let (a, old) = self.trail.pop().unwrap();
            if a & TEMP != 0 {
                self.temp_forward[(a & !TEMP) as usize] = old.forward;
            } else {
                self.states[a as usize] = old;
            }
        }
        self.temp.truncate(cp.temp);
        self.temp_forward.truncate(cp.temp);
        self.stack.clear();
        self.suffixes.clear();
    }

    /// Ends `cp`, keeping the current state.
    pub fn release(&mut self, cp: Checkpoint) {
        debug_assert!(self.checkpoints > 0);
        self.checkpoints -= 1;
        if self.checkpoints == 0 {
            self.trail.clear();
        } else {
            debug_assert!(cp.trail <= self.trail.len());
        }
    }

    // ---- node access ----

    #[inline]
    pub(crate) fn cell(&self, store: &Store, a: u32) -> Cell {
        if a & TEMP != 0 {
            self.temp[(a & !TEMP) as usize]
        } else {
            store.cell(a)
        }
    }

    #[inline]
    fn forward_of(&self, a: u32) -> u32 {
        if a & TEMP != 0 {
            self.temp_forward[(a & !TEMP) as usize]
        } else {
            // a node stored after the reset (by copy_out) has no mark yet
            match self.states.get(a as usize) {
                Some(m) if m.generation == self.generation => m.forward,
                _ => NONE,
            }
        }
    }

    #[inline]
    pub(crate) fn set_forward(&mut self, a: u32, to: u32) {
        if a & TEMP == 0 && a as usize >= self.states.len() {
            self.states.resize(a as usize + 1, NodeState::default());
        }
        if self.checkpoints > 0 {
            let old = if a & TEMP != 0 {
                NodeState {
                    generation: 0,
                    forward: self.temp_forward[(a & !TEMP) as usize],
                }
            } else {
                self.states[a as usize]
            };
            self.trail.push((a, old));
        }
        if a & TEMP != 0 {
            self.temp_forward[(a & !TEMP) as usize] = to;
        } else {
            self.states[a as usize] = NodeState {
                generation: self.generation,
                forward: to,
            };
        }
    }

    #[inline]
    pub(crate) fn deref(&self, store: &Store, mut a: u32) -> u32 {
        loop {
            let f = self.forward_of(a);
            if f != NONE {
                a = f;
                continue;
            }
            match self.cell(store, a).kind() {
                Kind::Ref(b) => a = b,
                _ => return a,
            }
        }
    }

    pub(crate) fn alloc(&mut self, n: usize) -> u32 {
        let a = self.temp.len() as u32 | TEMP;
        self.temp.resize(self.temp.len() + n, Cell::nil());
        self.temp_forward.resize(self.temp_forward.len() + n, NONE);
        a
    }

    #[inline]
    pub(crate) fn put(&mut self, a: u32, c: Cell) {
        self.temp[(a & !TEMP) as usize] = c;
    }

    pub(crate) fn alloc_cell(&mut self, c: Cell) -> u32 {
        let a = self.alloc(1);
        self.put(a, c);
        a
    }

    // ---- building nodes ----

    /// New node with the most general value allowed by `spec`.
    pub fn new_value(&mut self, spec: ValueSpec) -> NodeRef {
        NodeRef(self.alloc_cell(default_cell(spec)))
    }

    /// New node of type `t` (features not expanded).
    pub fn new_type(&mut self, t: TypeId) -> NodeRef {
        self.new_value(ValueSpec::of_type(t))
    }

    /// New string node.  `sym` must be interned in the store.
    pub fn new_string(&mut self, sym: u32) -> NodeRef {
        NodeRef(self.alloc_cell(Cell::string(sym)))
    }

    /// New integer node, or `None` if `v` is out of range.
    pub fn new_int(&mut self, v: i64) -> Option<NodeRef> {
        Cell::int(v).map(|c| NodeRef(self.alloc_cell(c)))
    }

    /// New float node, or `None` if `v` is not finite (a value that
    /// descriptions cannot write).
    pub fn new_float(&mut self, v: f32) -> Option<NodeRef> {
        v.is_finite()
            .then(|| NodeRef(self.alloc_cell(Cell::float(v))))
    }

    /// New list `[elems | tail]`; `tail` `None` closes the list.
    pub fn new_list(&mut self, elems: &[NodeRef], tail: Option<NodeRef>) -> NodeRef {
        if elems.is_empty() {
            return tail.unwrap_or_else(|| NodeRef(self.alloc_cell(Cell::nil())));
        }
        let n = elems.len() as u32;
        let a = self.alloc(n as usize + 2);
        self.put(a, Cell::list(TypeId::BOT, n));
        for (i, e) in elems.iter().enumerate() {
            self.put(a + 1 + i as u32, Cell::reference(e.0));
        }
        let tail = match tail {
            Some(t) => Cell::reference(t.0),
            None => Cell::nil(),
        };
        self.put(a + 1 + n, tail);
        NodeRef(a)
    }

    /// The value of feature `f` of `node`, expanding the node and narrowing
    /// its type to the introducer of `f` if necessary.  `None` if `f`
    /// cannot be appropriate for the node; the generation must then be reset.
    pub fn feature(&mut self, store: &Store, node: NodeRef, f: FeatId) -> Option<NodeRef> {
        let ts = store.type_system();
        let n = self.deref(store, node.0);
        if !matches!(self.cell(store, n).kind(), Kind::Struct(_) | Kind::Var(_)) {
            return None;
        }
        if let Some(v) = self.appropriate_feature(store, n, f) {
            return Some(v);
        }
        // Narrow the type to the introducer of `f`: then `f` is appropriate.
        let v = self.alloc_cell(Cell::var(ts.introducer(f)));
        if !self.unify(store, NodeRef(n), NodeRef(v)) {
            return None;
        }
        let n = self.deref(store, n);
        let v = self.appropriate_feature(store, n, f);
        debug_assert!(v.is_some());
        v
    }

    /// The value of feature `f` of the (dereferenced) node `n`, expanding
    /// it; `None` if `f` is not appropriate for its type.
    fn appropriate_feature(&mut self, store: &Store, n: u32, f: FeatId) -> Option<NodeRef> {
        let ts = store.type_system();
        match self.cell(store, n).kind() {
            Kind::Struct(t) => ts.slot(t, f).map(|i| NodeRef(n + 1 + i as u32)),
            Kind::Var(t) => {
                let i = ts.slot(t, f)?;
                let e = self.build_struct(ts, t, None, None);
                self.set_forward(n, e);
                Some(NodeRef(e + 1 + i as u32))
            }
            _ => None,
        }
    }

    // ---- unification ----

    /// Unifies two nodes.  On failure the generation must be reset.
    pub fn unify(&mut self, store: &Store, a: NodeRef, b: NodeRef) -> bool {
        let ts = store.type_system();
        self.stack.clear();
        self.suffixes.clear();
        self.stack.push((a.0, b.0));
        while let Some((x, y)) = self.stack.pop() {
            let x = self.deref(store, x);
            let y = self.deref(store, y);
            if x != y && !self.unify_nodes(store, ts, x, y) {
                if self.diagnosis.is_some() {
                    self.record_clash(store, x, y);
                }
                return false;
            }
        }
        true
    }

    // ---- diagnosis ----

    /// Starts recording the failures of unification (with paths from
    /// `roots`), until [`Unifier::take_clashes`].
    pub fn diagnose(&mut self, roots: Vec<NodeRef>) {
        self.diagnosis = Some(Box::new(Diagnosis {
            roots,
            clashes: Vec::new(),
        }));
    }

    /// Stops recording failures and returns those recorded, oldest first.
    pub fn take_clashes(&mut self) -> Vec<Clash> {
        self.diagnosis.take().map_or_else(Vec::new, |d| d.clashes)
    }

    fn record_clash(&mut self, store: &Store, x: u32, y: u32) {
        if self.diagnosis.as_ref().is_none_or(|d| d.clashes.len() >= MAX_CLASHES) {
            return;
        }
        let clash = Clash {
            at: self.path_to(store, x, y),
            left: self.describe(store, x),
            right: self.describe(store, y),
        };
        if let Some(d) = &mut self.diagnosis
            && !d.clashes.contains(&clash)
        {
            d.clashes.push(clash);
        }
    }

    /// The type of a node, or its value if atomic.
    fn describe(&self, store: &Store, a: u32) -> String {
        let ts = store.type_system();
        match self.cell(store, a).kind() {
            Kind::Var(t) | Kind::Struct(t) => ts.type_name(t).to_string(),
            Kind::List(..) => "nonempty list".to_string(),
            Kind::OpenList(_) => "list".to_string(),
            Kind::Nil => "[]".to_string(),
            Kind::String(sym) => format!("{:?}", store.symbols.name(sym)),
            Kind::Int(v) => v.to_string(),
            Kind::Float(v) => v.to_string(),
            Kind::Ref(_) => unreachable!(),
        }
    }

    /// The shortest path from a root to `x` or `y` (dereferenced nodes) in
    /// the current state: the index of the root and the steps.
    fn path_to(&self, store: &Store, x: u32, y: u32) -> Option<(usize, Vec<Step>)> {
        let ts = store.type_system();
        let roots = &self.diagnosis.as_ref()?.roots;
        // A suffix of a list made by the unifier is not reachable; it is
        // found by the slot of its first element.
        let first_slot = |a: u32| match self.cell(store, a).kind() {
            Kind::List(..) if a & TEMP != 0 => match self.cell(store, a + 1).kind() {
                Kind::Ref(s) => Some(s),
                _ => None,
            },
            _ => None,
        };
        let suffixes = [first_slot(x), first_slot(y)];
        let mut seen = FxHashSet::default();
        // (node, root, path, position of the node's first element if it is
        // a tail of the list at the path)
        let mut queue: VecDeque<(u32, usize, Vec<Step>, u32)> = roots
            .iter()
            .enumerate()
            .map(|(i, r)| (self.deref(store, r.0), i, Vec::new(), 0))
            .collect();
        while let Some((n, root, path, offset)) = queue.pop_front() {
            if n == x || n == y {
                return Some((root, path));
            }
            if !seen.insert(n) {
                continue;
            }
            match self.cell(store, n).kind() {
                Kind::Struct(t) => {
                    for (i, &(f, _)) in ts.features(t).iter().enumerate() {
                        let mut p = path.clone();
                        p.push(Step::Feat(f));
                        queue.push_back((self.deref(store, n + 1 + i as u32), root, p, 0));
                    }
                }
                Kind::List(_, len) => {
                    if (0..len).any(|k| suffixes.contains(&Some(n + 1 + k))) {
                        return Some((root, path));
                    }
                    for k in 0..len {
                        let mut p = path.clone();
                        p.push(Step::Elem(offset + k));
                        queue.push_back((self.deref(store, n + 1 + k), root, p, 0));
                    }
                    let tail = self.deref(store, n + 1 + len);
                    queue.push_back((tail, root, path, offset + len));
                }
                _ => {}
            }
        }
        None
    }

    fn unify_nodes(&mut self, store: &Store, ts: &TypeSystem, x: u32, y: u32) -> bool {
        use Kind::*;
        let kx = self.cell(store, x).kind();
        let ky = self.cell(store, y).kind();
        match (kx, ky) {
            (Var(s), Var(t)) => match ts.glb(s, t) {
                None => false,
                Some(g) if g == t => {
                    self.set_forward(x, y);
                    true
                }
                Some(g) if g == s => {
                    self.set_forward(y, x);
                    true
                }
                Some(g) => {
                    let n = self.alloc_cell(default_cell(ValueSpec::of_type(g)));
                    self.set_forward(x, n);
                    self.set_forward(y, n);
                    true
                }
            },
            (Var(s), _) => self.unify_var(ts, x, s, y, ky),
            (_, Var(t)) => self.unify_var(ts, y, t, x, kx),
            (Struct(s), Struct(t)) => self.unify_structs(ts, x, s, y, t),
            (List(..) | OpenList(_) | Nil, List(..) | OpenList(_) | Nil) => {
                self.unify_lists(ts, x, kx, y, ky)
            }
            (String(p), String(q)) if p == q => {
                self.set_forward(x, y);
                true
            }
            (Int(p), Int(q)) if p == q => {
                self.set_forward(x, y);
                true
            }
            (Float(p), Float(q)) if p.to_bits() == q.to_bits() => {
                self.set_forward(x, y);
                true
            }
            _ => false,
        }
    }

    /// Unifies an unexpanded node `x` of type `s` with a non-`Var` node `y`.
    fn unify_var(&mut self, ts: &TypeSystem, x: u32, s: TypeId, y: u32, ky: Kind) -> bool {
        let target = match ky {
            Kind::Struct(t) => return self.unify_var_struct(ts, x, s, y, t),
            Kind::Var(_) => unreachable!(),
            k => k.type_id(),
        };
        if ts.subsumes(s, target) {
            self.set_forward(x, y);
            true
        } else {
            false
        }
    }

    fn unify_var_struct(&mut self, ts: &TypeSystem, x: u32, s: TypeId, y: u32, t: TypeId) -> bool {
        let Some(g) = ts.glb(s, t) else { return false };
        if g == t {
            // The implicit values of x are at least as general as y's.
            self.set_forward(x, y);
        } else {
            let n = self.build_struct(ts, g, None, Some((y, t)));
            self.set_forward(x, n);
            self.set_forward(y, n);
        }
        true
    }

    fn unify_structs(&mut self, ts: &TypeSystem, x: u32, s: TypeId, y: u32, t: TypeId) -> bool {
        let Some(g) = ts.glb(s, t) else { return false };
        if g == t || g == s {
            // Forward the more general node to the more specific one, whose
            // features include all of the general one's.
            let (general, gt, specific, st) = if g == t { (x, s, y, t) } else { (y, t, x, s) };
            self.set_forward(general, specific);
            for (i, j) in ts.slots_in_subtype(gt, st).enumerate() {
                self.stack
                    .push((general + 1 + i as u32, specific + 1 + j as u32));
            }
        } else {
            let n = self.build_struct(ts, g, Some((x, s)), Some((y, t)));
            self.set_forward(x, n);
            self.set_forward(y, n);
        }
        true
    }

    /// Builds a temporary expanded node of type `g` whose arguments refer to
    /// those of the expanded nodes `a` and `b` (of supertypes of `g`), and
    /// schedules the unifications needed: common features of `a` and `b`,
    /// and values whose constraint is narrower in `g`.
    fn build_struct(
        &mut self,
        ts: &TypeSystem,
        g: TypeId,
        a: Option<(u32, TypeId)>,
        b: Option<(u32, TypeId)>,
    ) -> u32 {
        let gf = ts.features(g);
        let n = self.alloc(1 + gf.len());
        self.put(n, Cell::structure(g));
        let af = a.map_or(&[][..], |(_, t)| ts.features(t));
        let bf = b.map_or(&[][..], |(_, t)| ts.features(t));
        let (mut i, mut j) = (0, 0);
        for (k, &(f, spec)) in gf.iter().enumerate() {
            let slot = n + 1 + k as u32;
            // Features of a and b are subsets of those of g, in the same order.
            let ai = (i < af.len() && af[i].0 == f).then(|| {
                i += 1;
                i - 1
            });
            let bj = (j < bf.len() && bf[j].0 == f).then(|| {
                j += 1;
                j - 1
            });
            let (src, narrower) = match (ai, bj) {
                (Some(i), Some(j)) => {
                    let (ax, bx) = (a.unwrap().0, b.unwrap().0);
                    self.stack.push((ax + 1 + i as u32, bx + 1 + j as u32));
                    (Some(ax + 1 + i as u32), spec != af[i].1 && spec != bf[j].1)
                }
                (Some(i), None) => (Some(a.unwrap().0 + 1 + i as u32), spec != af[i].1),
                (None, Some(j)) => (Some(b.unwrap().0 + 1 + j as u32), spec != bf[j].1),
                (None, None) => (None, false),
            };
            match src {
                Some(src) => {
                    self.put(slot, Cell::reference(src));
                    if narrower {
                        let c = self.alloc_cell(default_cell(spec));
                        self.stack.push((slot, c));
                    }
                }
                None => self.put(slot, default_cell(spec)),
            }
        }
        n
    }

    fn unify_lists(&mut self, ts: &TypeSystem, x: u32, kx: Kind, y: u32, ky: Kind) -> bool {
        use Kind::*;
        match (kx, ky) {
            (Nil, Nil) | (OpenList(_), Nil) => self.set_forward(x, y),
            (Nil, OpenList(_)) => self.set_forward(y, x),
            (Nil, List(..)) | (List(..), Nil) => return false,
            (OpenList(e1), OpenList(e2)) => match ts.glb(e1, e2) {
                None => return false,
                Some(g) if g == e2 => self.set_forward(x, y),
                Some(g) if g == e1 => self.set_forward(y, x),
                Some(g) => {
                    let n = self.alloc_cell(Cell::open_list(g));
                    self.set_forward(x, n);
                    self.set_forward(y, n);
                }
            },
            (OpenList(e1), List(e2, n)) => return self.unify_open_list(ts, x, e1, y, e2, n),
            (List(e2, n), OpenList(e1)) => return self.unify_open_list(ts, y, e1, x, e2, n),
            (List(e1, n1), List(e2, n2)) => {
                let Some(g) = ts.glb(e1, e2) else {
                    return false;
                };
                let m = n1.min(n2);
                for i in 0..m {
                    self.stack.push((x + 1 + i, y + 1 + i));
                }
                if n1 == n2 {
                    self.stack.push((x + 1 + n1, y + 1 + n2));
                } else if n1 < n2 {
                    let s = self.suffix(y, e2, n2, m);
                    self.stack.push((x + 1 + n1, s));
                } else {
                    let s = self.suffix(x, e1, n1, m);
                    self.stack.push((y + 1 + n2, s));
                }
                // Elements of the result are lower bounds of e1 and e2, so
                // they satisfy g; only the header may need a new element type.
                let (long, el, nl) = if n1 >= n2 { (x, e1, n1) } else { (y, e2, n2) };
                let r = if el == g {
                    long
                } else {
                    self.relabel_list(long, g, nl)
                };
                if r != x {
                    self.set_forward(x, r);
                }
                if r != y {
                    self.set_forward(y, r);
                }
            }
            _ => unreachable!(),
        }
        true
    }

    /// Unifies an open list `x` (element type `e1`) with the list header `y`.
    fn unify_open_list(
        &mut self,
        ts: &TypeSystem,
        x: u32,
        e1: TypeId,
        y: u32,
        e2: TypeId,
        n: u32,
    ) -> bool {
        let Some(g) = ts.glb(e1, e2) else {
            return false;
        };
        if g == e2 {
            self.set_forward(x, y);
        } else {
            let r = self.relabel_list(y, g, n);
            for i in 0..n {
                let c = self.alloc_cell(default_cell(ValueSpec::of_type(g)));
                self.stack.push((y + 1 + i, c));
            }
            let c = self.alloc_cell(Cell::open_list(g));
            self.stack.push((y + 1 + n, c));
            self.set_forward(x, r);
            self.set_forward(y, r);
        }
        true
    }

    /// Temporary copy of the list header `l` (with `n` elements) with element
    /// type `g`; its slots refer to those of `l`.
    fn relabel_list(&mut self, l: u32, g: TypeId, n: u32) -> u32 {
        let r = self.alloc(n as usize + 2);
        self.put(r, Cell::list(g, n));
        for i in 0..=n {
            self.put(r + 1 + i, Cell::reference(l + 1 + i));
        }
        r
    }

    /// Temporary list of the elements of `l` from position `from` on,
    /// sharing them and the tail with `l`.
    fn suffix(&mut self, l: u32, e: TypeId, n: u32, from: u32) -> u32 {
        if let Some(&(_, _, r)) = self.suffixes.iter().find(|&&(m, f, _)| m == l && f == from) {
            return r;
        }
        let r = self.alloc((n - from) as usize + 2);
        self.suffixes.push((l, from, r));
        self.put(r, Cell::list(e, n - from));
        for i in from..=n {
            self.put(r + 1 + (i - from), Cell::reference(l + 1 + i));
        }
        r
    }

    // ---- copying out ----

    /// Argument slots of a node: `(first slot, count)`.
    #[inline]
    fn slots(&self, ts: &TypeSystem, k: Kind, a: u32) -> (u32, u32) {
        (a + 1, k.slot_count(ts))
    }

    /// Writes the feature structure rooted at `root`, as seen in the
    /// current generation, to the store in normal form.  Its cells are
    /// those from the pointer returned to the end of the store (the parser
    /// keeps signs as such ranges).
    pub fn copy_out(&mut self, store: &mut Store, root: NodeRef) -> FsPtr {
        self.copy_out_with(store, root, None)
    }

    /// Like [`Unifier::copy_out`], but the features removed by `restrictor`
    /// get their most general values wherever they occur.
    pub fn copy_out_with(
        &mut self,
        store: &mut Store,
        root: NodeRef,
        restrictor: Option<&Restrictor>,
    ) -> FsPtr {
        let ts = store.type_system().clone();
        let root = self.deref(store, root.0);
        self.find_shared(store, &ts, root, restrictor);
        self.emit(store, &ts, root, restrictor)
    }

    /// Pass 1 of copying out: stamps the nodes reachable from `root` (not
    /// through the features of `restrictor`), flagging those reached more
    /// than once.
    #[inline]
    fn find_shared(
        &mut self,
        store: &Store,
        ts: &TypeSystem,
        root: u32,
        restrictor: Option<&Restrictor>,
    ) {
        self.new_copy_stamp(store);
        self.visit(root);
        let mut stack = std::mem::take(&mut self.copy_stack);
        stack.clear();
        stack.push(root);
        while let Some(x) = stack.pop() {
            let k = self.cell(store, x).kind();
            let (start, n) = self.slots(ts, k, x);
            for i in 0..n {
                if let (Kind::Struct(t), Some(r)) = (k, restrictor)
                    && r.removes(ts.features(t)[i as usize].0)
                {
                    continue;
                }
                let c = self.deref(store, start + i);
                if self.visit(c) {
                    stack.push(c);
                }
            }
        }
        self.copy_stack = stack;
    }

    /// Pass 2 of copying out: writes the nodes in depth-first order.  A work
    /// item is (output slot, source node); the root's slot is the first cell
    /// of its block.
    #[inline]
    fn emit(
        &mut self,
        store: &mut Store,
        ts: &TypeSystem,
        root: u32,
        restrictor: Option<&Restrictor>,
    ) -> FsPtr {
        let out = store.cells.len() as u32;
        store.cells.push(Cell::nil());
        self.work.clear();
        self.work.push((out, root));
        while let Some((slot, src)) = self.work.pop() {
            if let Some(o) = self.copied(src) {
                store.cells[slot as usize] = Cell::reference(o);
                continue;
            }
            let c = self.cell(store, src);
            let is_root = slot == out && src == root;
            match c.kind() {
                Kind::Struct(t) if !self.is_collapsible(store, ts, src, t, restrictor) => {
                    let feats = ts.features(t);
                    let blk = self.block(store, slot, is_root, 1 + feats.len());
                    store.cells[blk as usize] = c;
                    self.set_copied(src, blk);
                    for (i, &(f, spec)) in feats.iter().enumerate().rev() {
                        let out_slot = blk + 1 + i as u32;
                        if restrictor.is_some_and(|r| r.removes(f)) {
                            store.cells[out_slot as usize] = default_cell(spec);
                        } else {
                            let a = self.deref(store, src + 1 + i as u32);
                            self.work.push((out_slot, a));
                        }
                    }
                }
                Kind::Struct(t) => {
                    store.cells[slot as usize] = Cell::var(t);
                    self.set_copied(src, slot);
                }
                Kind::List(e, n) => {
                    let mut elems = std::mem::take(&mut self.copy_elems);
                    let tail = self.list_elements(store, src, n, &mut elems);
                    let total = elems.len() as u32;
                    let blk = self.block(store, slot, is_root, total as usize + 2);
                    store.cells[blk as usize] = Cell::list(e, total);
                    self.set_copied(src, blk);
                    self.work.push((blk + 1 + total, tail));
                    for (i, &a) in elems.iter().enumerate().rev() {
                        self.work.push((blk + 1 + i as u32, a));
                    }
                    self.copy_elems = elems;
                }
                _ => {
                    store.cells[slot as usize] = c;
                    self.set_copied(src, slot);
                }
            }
        }
        FsPtr(out)
    }

    /// The elements of the list node `src` (of `n` elements) and of its
    /// unshared list tails, merged into one header, in `elems`; returns the
    /// tail after them.
    #[inline]
    fn list_elements(&self, store: &Store, src: u32, n: u32, elems: &mut Vec<u32>) -> u32 {
        elems.clear();
        let (mut cur, mut len) = (src, n);
        loop {
            for i in 0..len {
                elems.push(self.deref(store, cur + 1 + i));
            }
            let tl = self.deref(store, cur + 1 + len);
            match self.cell(store, tl).kind() {
                Kind::List(_, m) if self.unshared(tl) => (cur, len) = (tl, m),
                _ => return tl,
            }
        }
    }

    /// Starts the bookkeeping of a copy: a new (odd) stamp, and room for the
    /// nodes of `store` and the temporary ones.
    fn new_copy_stamp(&mut self, store: &Store) {
        self.copy_stamp = self.copy_stamp.wrapping_add(2) | 1;
        if self.copy_stamp == 1 {
            // wrapped: forget the stamps of old copies (not the forwarding
            // pointers of the current generation)
            for m in self.states.iter_mut().filter(|m| m.generation & 1 == 1) {
                *m = NodeState::default();
            }
            self.seen_temp.fill(Seen::default());
        }
        if self.states.len() < store.len() {
            self.states.resize(store.len(), NodeState::default());
        }
        if self.seen_temp.len() < self.temp.len() {
            self.seen_temp.resize(self.temp.len(), Seen::default());
        }
    }

    /// Records that the copy reaches node `a` (the end of its forwarding
    /// chain); true the first time.
    #[inline]
    fn visit(&mut self, a: u32) -> bool {
        let stamp = self.copy_stamp;
        if a & TEMP != 0 {
            let s = &mut self.seen_temp[(a & !TEMP) as usize];
            if s.stamp == stamp {
                s.copied |= SHARED;
                return false;
            }
            *s = Seen {
                stamp,
                copied: NOT_COPIED,
            };
        } else {
            let m = &mut self.states[a as usize];
            debug_assert!(m.generation != self.generation || m.forward == NONE);
            if m.generation == stamp {
                m.forward |= SHARED;
                return false;
            }
            *m = NodeState {
                generation: stamp,
                forward: NOT_COPIED,
            };
        }
        true
    }

    /// (shared, output address or `NOT_COPIED`) of node `a`, reached by the copy.
    #[inline]
    fn seen_of(&self, a: u32) -> (bool, u32) {
        let x = if a & TEMP != 0 {
            self.seen_temp[(a & !TEMP) as usize].copied
        } else {
            self.states[a as usize].forward
        };
        (x & SHARED != 0, x & !SHARED)
    }

    /// True if node `a` (reached by the copy) is reached only once.
    #[inline]
    fn unshared(&self, a: u32) -> bool {
        !self.seen_of(a).0
    }

    /// The output address of node `a` (reached by the copy), if written.
    #[inline]
    fn copied(&self, a: u32) -> Option<u32> {
        let o = self.seen_of(a).1;
        (o != NOT_COPIED).then_some(o)
    }

    #[inline]
    fn set_copied(&mut self, a: u32, to: u32) {
        debug_assert!(to < NOT_COPIED);
        if a & TEMP != 0 {
            let s = &mut self.seen_temp[(a & !TEMP) as usize];
            s.copied = s.copied & SHARED | to;
        } else {
            let m = &mut self.states[a as usize];
            m.forward = m.forward & SHARED | to;
        }
    }

    /// Allocates an output block of `n` cells for a non-atomic node and
    /// returns its address.  The root's block starts at its slot.
    fn block(&self, store: &mut Store, slot: u32, is_root: bool, n: usize) -> u32 {
        let len = store.cells.len();
        assert!(
            len + n <= Store::MAX_LEN,
            "store full: more than {} cells",
            Store::MAX_LEN
        );
        if is_root {
            store.cells.resize(len + n - 1, Cell::nil());
            slot
        } else {
            store.cells.resize(len + n, Cell::nil());
            store.cells[slot as usize] = Cell::reference(len as u32);
            len as u32
        }
    }

    /// True if all arguments of the `Struct` node are unshared and most
    /// general, or removed by the restrictor.
    fn is_collapsible(
        &self,
        store: &Store,
        ts: &TypeSystem,
        x: u32,
        t: TypeId,
        restrictor: Option<&Restrictor>,
    ) -> bool {
        ts.features(t).iter().enumerate().all(|(i, &(f, spec))| {
            if restrictor.is_some_and(|r| r.removes(f)) {
                return true;
            }
            let a = self.deref(store, x + 1 + i as u32);
            self.unshared(a) && self.cell(store, a) == default_cell(spec)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::fs;
    use crate::store::Node;
    use crate::types::{TypeDecl, TypeSystemBuilder, ValueRef};

    fn store() -> Store {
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
        Store::new(Arc::new(b.build().unwrap()))
    }

    /// Stores `s & F\f & G\g`, with F and G shared if `g` is `None`.
    fn make(store: &mut Store, u: &mut Unifier, f: &str, g: Option<&str>) -> FsPtr {
        let ts = store.type_system().clone();
        let t = |n| ts.type_id(n).unwrap();
        u.reset(store);
        let root = u.new_type(t("s"));
        let fv = u.feature(store, root, ts.feat_id("F").unwrap()).unwrap();
        let gv = u.feature(store, root, ts.feat_id("G").unwrap()).unwrap();
        let x = u.new_type(t(f));
        assert!(u.unify(store, fv, x));
        let y = match g {
            Some(g) => u.new_type(t(g)),
            None => fv,
        };
        assert!(u.unify(store, gv, y));
        u.copy_out(store, root)
    }

    #[test]
    fn copied_cells_are_the_same_iff_equivalent() {
        let mut store = store();
        let mut u = Unifier::new();
        let mut copy = |store: &mut Store, f, g| {
            let fs = make(store, &mut u, f, g);
            (fs, fs.0..store.len() as u32)
        };
        let (shared, shared_cells) = copy(&mut store, "b", None);
        let (bb, bb_cells) = copy(&mut store, "b", Some("b"));
        let (bc, bc_cells) = copy(&mut store, "b", Some("c"));
        let (shared2, shared2_cells) = copy(&mut store, "b", None);
        assert!(store.equivalent(shared, shared2));
        assert!(store.same_cells(shared_cells.clone(), shared2_cells.clone()));
        assert_eq!(
            store.hash_cells(shared_cells.clone()),
            store.hash_cells(shared2_cells)
        );
        for (fs, cells) in [(bb, bb_cells), (bc, bc_cells)] {
            assert!(!store.equivalent(shared, fs));
            assert!(!store.same_cells(shared_cells.clone(), cells));
        }
    }

    #[test]
    fn generation_wraparound_clears_stale_forwarding() {
        let mut store = store();
        let mut u = Unifier::new();
        let shared = make(&mut store, &mut u, "a", None);
        let bc = make(&mut store, &mut u, "b", Some("c"));
        let bb = make(&mut store, &mut u, "b", Some("b"));
        u.generation = u32::MAX - 7;
        // the copies' stamps wrap too (during the same rounds)
        u.copy_stamp = u32::MAX - 6;
        for round in 0..8 {
            // F and G are shared, so b and c clash; with b and b it succeeds.
            assert!(
                fs::unify(&mut u, &mut store, shared, bc).is_none(),
                "round {round}"
            );
            let r = fs::unify(&mut u, &mut store, shared, bb).expect("unifiable");
            let ts = store.type_system();
            let (f, g) = (store.arg(r, 0), store.arg(r, 1));
            assert_eq!(store.id(f), store.id(g));
            assert_eq!(store.node(f), Node::Var(ts.type_id("b").unwrap()));
        }
        assert!(
            u.generation < 40 && u.generation.is_multiple_of(2),
            "the counter wrapped"
        );
        assert!(
            u.copy_stamp < 40 && u.copy_stamp % 2 == 1,
            "the copies' stamps wrapped"
        );
    }

    #[test]
    fn copies_of_temporary_nodes_with_a_large_stamp() {
        let mut store = store();
        let mut u = Unifier::new();
        let ts = store.type_system().clone();
        let t = |n| ts.type_id(n).unwrap();
        let (f, g) = (ts.feat_id("F").unwrap(), ts.feat_id("G").unwrap());
        // the stamps of the copies have the top bit from here on
        u.copy_stamp = (1 << 31) + 5;
        for _ in 0..2 {
            u.reset(&store);
            let root = u.new_type(t("s"));
            let fv = u.feature(&store, root, f).unwrap();
            let gv = u.feature(&store, root, g).unwrap();
            // expanded only: the copy is the type alone
            let r = u.copy_out(&mut store, root);
            assert_eq!(store.node(r), Node::Var(t("s")));
            // F and G shared
            assert!(u.unify(&store, fv, gv));
            let r = u.copy_out(&mut store, root);
            assert_eq!(store.id(store.arg(r, 0)), store.id(store.arg(r, 1)));
            // not shared: the same cells as the copy of the stored structure
            u.reset(&store);
            let root = u.new_type(t("s"));
            let fv = u.feature(&store, root, f).unwrap();
            let b = u.new_type(t("b"));
            assert!(u.unify(&store, fv, b));
            let (from, r) = (store.len() as u32, u.copy_out(&mut store, root));
            let (from2, r2) = (store.len() as u32, u.copy_out(&mut store, r.into()));
            assert!(store.same_cells(from..from2, from2..store.len() as u32));
            assert!(store.equivalent(r, r2));
        }
    }

    #[test]
    fn checkpoints_undo_unifications() {
        let mut store = store();
        let mut u = Unifier::new();
        let ts = store.type_system().clone();
        let t = |n| ts.type_id(n).unwrap();
        let (f, g) = (ts.feat_id("F").unwrap(), ts.feat_id("G").unwrap());
        u.reset(&store);
        let root = u.new_type(t("s"));
        let fv = u.feature(&store, root, f).unwrap();
        let gv = u.feature(&store, root, g).unwrap();

        let outer = u.checkpoint();
        let b = u.new_type(t("b"));
        assert!(u.unify(&store, fv, b));
        let inner = u.checkpoint();
        // F and G shared, then G made c: fails (b and c clash).
        assert!(u.unify(&store, fv, gv));
        let c = u.new_type(t("c"));
        assert!(!u.unify(&store, gv, c));
        u.rollback(&inner);
        u.release(inner);
        // Back to F = b with G unconstrained.
        let c = u.new_type(t("c"));
        assert!(u.unify(&store, gv, c));
        let r = u.copy_out(&mut store, root);
        assert_eq!(store.node(store.arg(r, 0)), Node::Var(t("b")));
        assert_eq!(store.node(store.arg(r, 1)), Node::Var(t("c")));
        u.rollback(&outer);
        u.release(outer);
        let r = u.copy_out(&mut store, root);
        assert_eq!(store.node(r), Node::Var(t("s")), "everything undone");
    }
}
