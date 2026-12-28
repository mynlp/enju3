//! `append(A, B, C)`: the cases of the goal by what is known of its lists,
//! for parsing (lib.rs) and for workspaces (workspace.rs).

use tfs_core::{ListView, NodeRef, Store, Unifier};

/// How `append(A, B, C)` can be solved now.
pub(crate) enum Append {
    /// A or C is not a list: no solution.
    Fails,
    /// A is closed: one solution, C = A's items followed by B (`concat`).
    Concat(Vec<NodeRef>),
    /// A is open and C closed: a solution for each split of C's items
    /// (`split`, k = 0 ..= items).
    Splits(Vec<NodeRef>),
    /// A and C are open: not yet determinate.
    Open,
}

impl Append {
    pub(crate) fn of(u: &Unifier, s: &Store, a: NodeRef, c: NodeRef) -> Append {
        match u.list_view(s, a) {
            None => Append::Fails,
            Some(ListView::Closed(items)) => Append::Concat(items),
            Some(ListView::Open(..)) => match u.list_view(s, c) {
                None => Append::Fails,
                Some(ListView::Closed(items)) => Append::Splits(items),
                Some(ListView::Open(..)) => Append::Open,
            },
        }
    }
}

/// C = `items` followed by B.
pub(crate) fn concat(
    u: &mut Unifier,
    s: &Store,
    items: &[NodeRef],
    b: NodeRef,
    c: NodeRef,
) -> bool {
    let l = u.new_list(items, Some(b));
    u.unify(s, c, l)
}

/// A = the first `k` items, B = the others.
pub(crate) fn split(
    u: &mut Unifier,
    s: &Store,
    a: NodeRef,
    b: NodeRef,
    items: &[NodeRef],
    k: usize,
) -> bool {
    let la = u.new_list(&items[..k], None);
    let lb = u.new_list(&items[k..], None);
    u.unify(s, a, la) && u.unify(s, b, lb)
}
