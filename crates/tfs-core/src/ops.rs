//! Operations on the nodes of the current generation for grammar
//! development: lists, paths with expansion, replacing a feature's value and
//! generalizing a node's type.  Changes apply to a node, so every path that
//! shares the node sees them.  The operations on whole stored feature
//! structures are in [`crate::fs`].

use crate::cell::{Cell, Kind};
use crate::path::Step;
use crate::store::Store;
use crate::types::{FeatId, TypeId, ValueSpec};
use crate::unify::{NodeRef, Unifier, default_cell};

/// A list as seen in the current generation.
#[derive(Clone, Debug, PartialEq)]
pub enum ListView {
    /// All elements are known.
    Closed(Vec<NodeRef>),
    /// The elements are followed by an unknown tail (an open list or a most
    /// general node).
    Open(Vec<NodeRef>, NodeRef),
}

impl Unifier {
    /// The elements of a list node, or `None` if the node is not a list.  A
    /// cyclic list is seen as open: its elements up to where the cycle was
    /// found (at most twice around it), and the header reached again.
    pub fn list_view(&self, store: &Store, node: NodeRef) -> Option<ListView> {
        let mut elems = Vec::new();
        let mut x = self.deref(store, node.0);
        // Brent's cycle detection on the headers
        let (mut seen, mut steps, mut power) = (x, 0u64, 1u64);
        loop {
            match self.cell(store, x).kind() {
                Kind::List(_, n) => {
                    elems.extend((0..n).map(|i| NodeRef(x + 1 + i)));
                    x = self.deref(store, x + 1 + n);
                    if x == seen {
                        return Some(ListView::Open(elems, NodeRef(x)));
                    }
                    steps += 1;
                    if steps == power {
                        (seen, steps, power) = (x, 0, power * 2);
                    }
                }
                Kind::Nil => return Some(ListView::Closed(elems)),
                Kind::OpenList(_) | Kind::Var(TypeId::BOT) => {
                    return Some(ListView::Open(elems, NodeRef(x)));
                }
                _ => return None,
            }
        }
    }

    /// The node at `path` from `node`, expanding nodes, narrowing types and
    /// extending open lists as needed.  `None` if the path cannot exist;
    /// the generation must then be reset.
    pub fn path_node(&mut self, store: &Store, node: NodeRef, path: &[Step]) -> Option<NodeRef> {
        path.iter().try_fold(node, |n, &step| match step {
            Step::Feat(f) => self.feature(store, n, f),
            Step::Elem(k) => self.element(store, n, k),
        })
    }

    /// The `k`-th element of a list node, extending an open list.
    pub fn element(&mut self, store: &Store, node: NodeRef, mut k: u32) -> Option<NodeRef> {
        let mut x = self.deref(store, node.0);
        loop {
            match self.cell(store, x).kind() {
                Kind::List(_, n) if k < n => return Some(NodeRef(x + 1 + k)),
                Kind::List(_, n) => {
                    k -= n;
                    x = self.deref(store, x + 1 + n);
                }
                Kind::OpenList(e) | Kind::Var(e @ TypeId::BOT) => {
                    let elem = self.new_value(ValueSpec::of_type(e));
                    let tail = self.new_value(ValueSpec::List(e));
                    let l = self.new_list(&[elem], Some(tail));
                    if !self.unify(store, NodeRef(x), l) {
                        return None;
                    }
                    x = self.deref(store, x);
                }
                _ => return None,
            }
        }
    }

    /// Replaces the value of feature `f` of `node` by `value`, or by the
    /// most general value if `None`.  False if `f` cannot be appropriate or
    /// the value violates its constraint.
    pub fn replace_feature(
        &mut self,
        store: &Store,
        node: NodeRef,
        f: FeatId,
        value: Option<NodeRef>,
    ) -> bool {
        if self.feature(store, node, f).is_none() {
            return false;
        }
        let ts = store.type_system();
        let x = self.deref(store, node.0);
        let Kind::Struct(t) = self.cell(store, x).kind() else {
            unreachable!()
        };
        let feats = ts.features(t);
        let k = ts.slot(t, f).unwrap() as u32;
        let spec = feats[k as usize].1;
        let y = self.alloc(1 + feats.len());
        self.put(y, Cell::structure(t));
        for i in 0..feats.len() as u32 {
            self.put(y + 1 + i, Cell::reference(x + 1 + i));
        }
        self.set_forward(x, y);
        match value {
            None => {
                self.put(y + 1 + k, default_cell(spec));
                true
            }
            Some(v) => {
                self.put(y + 1 + k, Cell::reference(v.0));
                let d = self.new_value(spec);
                self.unify(store, v, d)
            }
        }
    }

    /// Changes the type of `node` to a supertype `t`, dropping the features
    /// not appropriate for `t`.  False if `t` does not subsume its type.
    pub fn generalize_type(&mut self, store: &Store, node: NodeRef, t: TypeId) -> bool {
        let ts = store.type_system();
        let x = self.deref(store, node.0);
        let k = self.cell(store, x).kind();
        let current = k.type_id();
        if !ts.subsumes(t, current) {
            return false;
        }
        if t == current {
            return true;
        }
        let tf = ts.features(t);
        let y = match k {
            Kind::Struct(s) if !tf.is_empty() => {
                let y = self.alloc(1 + tf.len());
                self.put(y, Cell::structure(t));
                for (i, j) in ts.slots_in_subtype(t, s).enumerate() {
                    self.put(y + 1 + i as u32, Cell::reference(x + 1 + j as u32));
                }
                y
            }
            _ => self.alloc_cell(default_cell(ValueSpec::of_type(t))),
        };
        self.set_forward(x, y);
        true
    }
}
