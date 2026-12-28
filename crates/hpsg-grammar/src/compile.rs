//! Compiling declarations into stored feature structures.
//!
//! A declaration is compiled into one list feature structure
//!
//! ```text
//! [ param_1, ..., param_n, goal_1, ..., goal_k ]
//! ```
//!
//! so that sharing among parameters and goals is structure sharing.  Goals
//! without disjunction are unified in at compile time and leave no trace.
//! The remaining goals are stored as
//!
//! - a disjunctive equation: a list of alternatives, each a list
//!   `[p_1, s_1, p_2, s_2, ...]`.  An alternative is built separately (with
//!   its equation already unified); `p_i` is its node for a variable shared
//!   with the rest of the declaration and `s_i` the declaration's node for
//!   that variable.  Choosing the alternative unifies each `p_i` with `s_i`.
//! - `append(A, B, C)`: a list `[A, B, C]`.

use rustc_hash::{FxHashMap, FxHashSet};
use tfs_core::{FsPtr, NodeRef, Restrictor, Store, Unifier, fs};
use tfs_text::{FsError, FsErrorKind, Term, TermBuilder, TermKind, intern_strings};

use crate::GrammarError;
use crate::syntax::{Decl, Goal, MacroDef};

/// Bound on the number of alternatives of one equation.
const MAX_DISJUNCTS: usize = 10_000;

/// Bounds on a term with its macros expanded: its depth (the expansion and
/// the compilation recurse) and its number of nodes.
const MAX_EXPANDED_DEPTH: usize = 512;
const MAX_EXPANDED_SIZE: usize = 1_000_000;

#[derive(Clone, Debug)]
pub(crate) enum CGoal<N = FsPtr> {
    /// Alternatives, each a list of (alternative node, declaration node).
    Disj(Vec<Vec<(N, N)>>),
    Append(N, N, N),
}

impl<N: Copy> CGoal<N> {
    /// The goal with its nodes mapped.
    pub fn map<M>(&self, mut f: impl FnMut(N) -> M) -> CGoal<M> {
        match self {
            CGoal::Disj(alts) => CGoal::Disj(
                alts.iter()
                    .map(|links| links.iter().map(|&(p, s)| (f(p), f(s))).collect())
                    .collect(),
            ),
            &CGoal::Append(a, b, c) => CGoal::Append(f(a), f(b), f(c)),
        }
    }

    /// The goal's nodes, in the order [`CGoal::map`] visits them.
    pub fn nodes(&self, out: &mut Vec<N>) {
        match self {
            CGoal::Disj(alts) => out.extend(alts.iter().flatten().flat_map(|&(p, s)| [p, s])),
            &CGoal::Append(a, b, c) => out.extend([a, b, c]),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Compiled {
    pub fs: FsPtr,
    pub params: Vec<FsPtr>,
    pub goals: Vec<CGoal>,
}

impl Compiled {
    /// The shapes of the goals, for reading a copy back with [`read_back`].
    pub fn shapes(&self) -> Vec<Option<Vec<usize>>> {
        self.goals
            .iter()
            .map(|g| match g {
                CGoal::Append(..) => None,
                CGoal::Disj(alts) => Some(alts.iter().map(Vec::len).collect()),
            })
            .collect()
    }
}

fn error(line: u32, col: u32, message: impl Into<String>) -> GrammarError {
    GrammarError {
        line,
        col,
        message: message.into(),
    }
}

fn fs_error(e: FsError) -> GrammarError {
    match e.kind {
        // macros are expanded in rules
        FsErrorKind::Unexpanded => error(
            e.line,
            e.col,
            "disjunction or relation call not allowed here",
        ),
        kind => error(e.line, e.col, kind.to_string()),
    }
}

/// Macro definitions, expanded on use with fresh variables.
pub(crate) struct Macros<'a> {
    defs: FxHashMap<&'a str, &'a MacroDef>,
    counter: usize,
    /// The depth and the size of the term being expanded.
    depth: usize,
    size: usize,
}

impl<'a> Macros<'a> {
    /// The macros `defs`, and those of `base` that `defs` does not define.
    pub fn new(defs: &'a [MacroDef], base: &'a [MacroDef]) -> Result<Self, GrammarError> {
        let mut map: FxHashMap<&str, &MacroDef> =
            base.iter().map(|d| (d.name.as_str(), d)).collect();
        let mut own = FxHashSet::default();
        for d in defs {
            if !own.insert(d.name.as_str()) {
                return Err(error(
                    d.line,
                    d.col,
                    format!("macro `@{}` is defined twice", d.name),
                ));
            }
            map.insert(d.name.as_str(), d);
        }
        Ok(Macros {
            defs: map,
            counter: 0,
            depth: 0,
            size: 0,
        })
    }

    /// Replaces macro references in a term by renamed copies of their bodies.
    pub fn expand(&mut self, t: &Term) -> Result<Term, GrammarError> {
        (self.depth, self.size) = (0, 0);
        self.expand_in(t, &mut Vec::new())
    }

    fn expand_in(&mut self, t: &Term, active: &mut Vec<String>) -> Result<Term, GrammarError> {
        self.size += 1;
        if self.depth >= MAX_EXPANDED_DEPTH || self.size > MAX_EXPANDED_SIZE {
            let what = if self.size > MAX_EXPANDED_SIZE {
                format!("over {MAX_EXPANDED_SIZE} nodes")
            } else {
                format!("nested over {MAX_EXPANDED_DEPTH} deep")
            };
            return Err(error(t.line, t.col, format!("the term with its macros expanded is {what}")));
        }
        self.depth += 1;
        let r = self.expand_node(t, active);
        self.depth -= 1;
        r
    }

    fn expand_node(&mut self, t: &Term, active: &mut Vec<String>) -> Result<Term, GrammarError> {
        let kind = match &t.kind {
            TermKind::Macro(name) => {
                if active.contains(name) {
                    return Err(error(
                        t.line,
                        t.col,
                        format!("macro `@{name}` refers to itself"),
                    ));
                }
                let def = *self
                    .defs
                    .get(name.as_str())
                    .ok_or_else(|| error(t.line, t.col, format!("unknown macro `@{name}`")))?;
                self.counter += 1;
                let renamed = rename(&def.body, &format!("#{}", self.counter));
                active.push(name.clone());
                let body = self.expand_in(&renamed, active)?;
                active.pop();
                return Ok(body);
            }
            TermKind::Feat(f, v) => TermKind::Feat(f.clone(), Box::new(self.expand_in(v, active)?)),
            TermKind::And(ts) => TermKind::And(self.expand_all(ts, active)?),
            TermKind::Or(ts) => TermKind::Or(self.expand_all(ts, active)?),
            TermKind::Call(n, ts) => TermKind::Call(n.clone(), self.expand_all(ts, active)?),
            TermKind::List(items, tail) => TermKind::List(
                self.expand_all(items, active)?,
                tail.as_ref()
                    .map(|t| self.expand_in(t, active).map(Box::new))
                    .transpose()?,
            ),
            k => k.clone(),
        };
        Ok(Term {
            kind,
            line: t.line,
            col: t.col,
        })
    }

    fn expand_all(
        &mut self,
        ts: &[Term],
        active: &mut Vec<String>,
    ) -> Result<Vec<Term>, GrammarError> {
        ts.iter().map(|t| self.expand_in(t, active)).collect()
    }
}

/// Copies a term with every variable name suffixed.
fn rename(t: &Term, suffix: &str) -> Term {
    let kind = match &t.kind {
        TermKind::Var(v) => TermKind::Var(format!("{v}{suffix}")),
        TermKind::Feat(f, v) => TermKind::Feat(f.clone(), Box::new(rename(v, suffix))),
        TermKind::And(ts) => TermKind::And(ts.iter().map(|t| rename(t, suffix)).collect()),
        TermKind::Or(ts) => TermKind::Or(ts.iter().map(|t| rename(t, suffix)).collect()),
        TermKind::Call(n, ts) => {
            TermKind::Call(n.clone(), ts.iter().map(|t| rename(t, suffix)).collect())
        }
        TermKind::List(items, tail) => TermKind::List(
            items.iter().map(|t| rename(t, suffix)).collect(),
            tail.as_ref().map(|t| Box::new(rename(t, suffix))),
        ),
        k => k.clone(),
    };
    Term {
        kind,
        line: t.line,
        col: t.col,
    }
}

fn with_kind(t: &Term, kind: TermKind) -> Term {
    Term {
        kind,
        line: t.line,
        col: t.col,
    }
}

/// The disjunction-free alternatives of a term.
fn alternatives(t: &Term) -> Result<Vec<Term>, GrammarError> {
    let product = |parts: Vec<Vec<Term>>| -> Result<Vec<Vec<Term>>, GrammarError> {
        let mut acc: Vec<Vec<Term>> = vec![Vec::new()];
        for alts in parts {
            if acc.len() * alts.len() > MAX_DISJUNCTS {
                return Err(error(t.line, t.col, "too many alternatives"));
            }
            acc = acc
                .iter()
                .flat_map(|prefix| {
                    alts.iter().map(move |a| {
                        let mut v = prefix.clone();
                        v.push(a.clone());
                        v
                    })
                })
                .collect();
        }
        Ok(acc)
    };
    Ok(match &t.kind {
        TermKind::Or(ts) => {
            let mut out = Vec::new();
            for t in ts {
                out.extend(alternatives(t)?);
            }
            out
        }
        TermKind::And(ts) => {
            let parts = ts.iter().map(alternatives).collect::<Result<Vec<_>, _>>()?;
            product(parts)?
                .into_iter()
                .map(|v| with_kind(t, TermKind::And(v)))
                .collect()
        }
        TermKind::Feat(f, v) => alternatives(v)?
            .into_iter()
            .map(|a| with_kind(t, TermKind::Feat(f.clone(), Box::new(a))))
            .collect(),
        TermKind::List(items, tail) => {
            let mut parts = items
                .iter()
                .map(alternatives)
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(tail) = tail {
                parts.push(alternatives(tail)?);
            }
            product(parts)?
                .into_iter()
                .map(|mut v| {
                    let tail = tail.as_ref().map(|_| Box::new(v.pop().unwrap()));
                    with_kind(t, TermKind::List(v, tail))
                })
                .collect()
        }
        TermKind::Call(..) => {
            return Err(error(
                t.line,
                t.col,
                "relation calls cannot be nested in terms",
            ));
        }
        _ => vec![t.clone()],
    })
}

fn collect_vars(t: &Term, out: &mut FxHashSet<String>) {
    match &t.kind {
        TermKind::Var(v) => {
            out.insert(v.clone());
        }
        TermKind::Feat(_, v) => collect_vars(v, out),
        TermKind::And(ts) | TermKind::Or(ts) | TermKind::Call(_, ts) => {
            ts.iter().for_each(|t| collect_vars(t, out))
        }
        TermKind::List(items, tail) => {
            items.iter().for_each(|t| collect_vars(t, out));
            if let Some(t) = tail {
                collect_vars(t, out);
            }
        }
        _ => {}
    }
}

enum Prepared {
    Eq(Term, Term),
    Disj(Vec<(Term, Term)>, FxHashSet<String>),
    Append(Term, Term, Term),
}

/// Compiles a declaration (after macro expansion).
pub(crate) fn compile(
    store: &mut Store,
    u: &mut Unifier,
    decl: &Decl,
    macros: &mut Macros,
) -> Result<Compiled, GrammarError> {
    // Expand macros and split goals into deterministic and disjunctive ones.
    let mut prepared = Vec::new();
    for g in &decl.goals {
        prepared.push(match g {
            Goal::Eq(l, r) => {
                let (l, r) = (macros.expand(l)?, macros.expand(r)?);
                let (la, ra) = (alternatives(&l)?, alternatives(&r)?);
                if la.len() == 1 && ra.len() == 1 {
                    Prepared::Eq(l, r)
                } else {
                    if la.len() * ra.len() > MAX_DISJUNCTS {
                        return Err(error(l.line, l.col, "too many alternatives"));
                    }
                    let pairs = la
                        .iter()
                        .flat_map(|a| ra.iter().map(move |b| (a.clone(), b.clone())))
                        .collect();
                    Prepared::Disj(pairs, FxHashSet::default())
                }
            }
            Goal::Append(a, b, c) => {
                let terms = [macros.expand(a)?, macros.expand(b)?, macros.expand(c)?];
                for t in &terms {
                    if alternatives(t)?.len() != 1 {
                        return Err(error(t.line, t.col, "disjunction in an argument of append"));
                    }
                }
                let [a, b, c] = terms;
                Prepared::Append(a, b, c)
            }
        });
    }
    // Variables of a disjunctive goal that also occur elsewhere are shared;
    // the others are local to each alternative.
    let goal_vars: Vec<FxHashSet<String>> = prepared
        .iter()
        .map(|p| {
            let mut vs = FxHashSet::default();
            match p {
                Prepared::Eq(l, r) => [l, r].iter().for_each(|t| collect_vars(t, &mut vs)),
                Prepared::Disj(pairs, _) => pairs.iter().for_each(|(l, r)| {
                    collect_vars(l, &mut vs);
                    collect_vars(r, &mut vs);
                }),
                Prepared::Append(a, b, c) => {
                    [a, b, c].iter().for_each(|t| collect_vars(t, &mut vs))
                }
            }
            vs
        })
        .collect();
    for i in 0..prepared.len() {
        if let Prepared::Disj(_, shared) = &mut prepared[i] {
            for v in &goal_vars[i] {
                let elsewhere = decl.params.contains(v)
                    || goal_vars
                        .iter()
                        .enumerate()
                        .any(|(j, vs)| j != i && vs.contains(v));
                if elsewhere {
                    shared.insert(v.clone());
                }
            }
        }
    }

    for p in &prepared {
        match p {
            Prepared::Eq(l, r) => [l, r].iter().for_each(|t| intern_strings(store, t)),
            Prepared::Disj(pairs, _) => pairs.iter().for_each(|(l, r)| {
                intern_strings(store, l);
                intern_strings(store, r);
            }),
            Prepared::Append(a, b, c) => [a, b, c].iter().for_each(|t| intern_strings(store, t)),
        }
    }

    u.reset(store);
    let store_ref: &Store = store;
    let mut main = TermBuilder::new(store_ref);
    let params: Vec<NodeRef> = decl.params.iter().map(|v| main.var(u, v)).collect();
    // Deterministic goals first, so that alternatives are checked against
    // everything known.
    for p in &prepared {
        if let Prepared::Eq(l, r) = p {
            let ln = main.build(u, l).map_err(fs_error)?;
            let rn = main.build(u, r).map_err(fs_error)?;
            if !u.unify(store_ref, ln, rn) {
                return Err(error(l.line, l.col, "inconsistent equation"));
            }
        }
    }
    // Remaining goals, each as one list element after the parameters.
    let mut goal_nodes = Vec::new();
    let mut goal_shapes = Vec::new(); // number of links per alternative, or None for append
    for p in &prepared {
        match p {
            Prepared::Eq(..) => {}
            Prepared::Append(a, b, c) => {
                let mut ns = Vec::new();
                for t in [a, b, c] {
                    ns.push(main.build(u, t).map_err(fs_error)?);
                }
                goal_nodes.push(u.new_list(&ns, None));
                goal_shapes.push(None);
            }
            Prepared::Disj(pairs, shared) => {
                let mut shared: Vec<&String> = shared.iter().collect();
                shared.sort();
                // Create the declaration's nodes now: nodes made while an
                // alternative is tried are discarded with it.
                for v in &shared {
                    main.var(u, v);
                }
                let mut alts = Vec::new();
                let mut links_per_alt = Vec::new();
                for (l, r) in pairs {
                    let mut alt = TermBuilder::new(store_ref);
                    let cp = u.checkpoint();
                    let built = alt.build(u, l).and_then(|ln| Ok((ln, alt.build(u, r)?)));
                    let ok = match built {
                        Ok((ln, rn)) => u.unify(store_ref, ln, rn),
                        Err(FsError {
                            kind: FsErrorKind::Inconsistent,
                            ..
                        }) => false,
                        Err(e) => return Err(fs_error(e)),
                    };
                    // Check the alternative against the declaration as it is.
                    let mut links = Vec::new();
                    let mut vs = FxHashSet::default();
                    collect_vars(l, &mut vs);
                    collect_vars(r, &mut vs);
                    let consistent = ok
                        && shared.iter().filter(|v| vs.contains(v.as_str())).all(|v| {
                            let pnode = alt.var(u, v);
                            let snode = main.var(u, v);
                            links.push((pnode, snode));
                            let probe = u.checkpoint();
                            let fine = u.unify(store_ref, pnode, snode);
                            u.rollback(&probe);
                            u.release(probe);
                            fine
                        });
                    if consistent {
                        u.release(cp);
                        let flat: Vec<NodeRef> = links.iter().flat_map(|&(p, s)| [p, s]).collect();
                        alts.push(u.new_list(&flat, None));
                        links_per_alt.push(links.len());
                    } else {
                        u.rollback(&cp);
                        u.release(cp);
                    }
                }
                if alts.is_empty() {
                    let (l, _) = &pairs[0];
                    return Err(error(
                        l.line,
                        l.col,
                        "no alternative of this equation is consistent",
                    ));
                }
                goal_nodes.push(u.new_list(&alts, None));
                goal_shapes.push(Some(links_per_alt));
            }
        }
    }
    let mut elems = params.clone();
    elems.extend(goal_nodes);
    let root = u.new_list(&elems, None);
    let fs = u.copy_out(store, root);
    Ok(read_back(store, fs, decl.params.len(), &goal_shapes))
}

/// Locates parameters and goals in a stored declaration.
pub(crate) fn read_back(
    store: &Store,
    fs: FsPtr,
    n_params: usize,
    shapes: &[Option<Vec<usize>>],
) -> Compiled {
    let elems = store.list_items(fs);
    let params = elems[..n_params].to_vec();
    let goals = shapes
        .iter()
        .enumerate()
        .map(|(i, shape)| {
            let g = elems[n_params + i];
            match shape {
                None => {
                    let abc = store.list_items(g);
                    CGoal::Append(abc[0], abc[1], abc[2])
                }
                Some(_) => CGoal::Disj(
                    store
                        .list_items(g)
                        .into_iter()
                        .map(|alt| {
                            store
                                .list_items(alt)
                                .chunks(2)
                                .map(|c| (c[0], c[1]))
                                .collect()
                        })
                        .collect(),
                ),
            }
        })
        .collect();
    Compiled { fs, params, goals }
}

/// The parse-phase version: the restrictor applied to the whole
/// declaration, and goals dropped that no longer touch the parameters.
pub(crate) fn restrict(
    store: &mut Store,
    u: &mut Unifier,
    full: &Compiled,
    restrictor: &Restrictor,
) -> Compiled {
    let fs = fs::copy_restricted(u, store, full.fs, restrictor);
    let mut c = read_back(store, fs, full.params.len(), &full.shapes());
    let mut reachable = FxHashSet::default();
    for &p in &c.params {
        reachable.extend(store.in_degrees(p).into_keys());
    }
    // A goal is kept if it mentions a node of the restricted parameters.
    // One that mentions only nodes of goals dropped is dropped too, although
    // it may constrain the parameters through them: parsing with fewer
    // constraints only finds more (restricted) signs, and the full phase
    // evaluates all goals.
    let touches = |f: &FsPtr| reachable.contains(&store.id(*f).0);
    c.goals.retain(|g| match g {
        CGoal::Append(a, b, cc) => [a, b, cc].into_iter().any(touches),
        CGoal::Disj(alts) => alts.iter().flatten().any(|(_, s)| touches(s)),
    });
    c
}
