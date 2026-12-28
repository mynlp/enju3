//! Applying rules and the root condition to nodes of a [`Workspace`], for
//! grammar development (e.g. enju3-devel's inverse schemas: building the signs of a
//! derivation top-down from its root).
//!
//! A rule is applied in the full phase: its stored structure (in the store
//! of the grammar) is copied into the workspace, its mother and daughters are
//! unified with the given nodes, and its remaining goals are evaluated.  The
//! first solution (in the order [`Grammar::apply`] enumerates them:
//! alternatives of a disjunction in order, the splits of an `append` from
//! the shortest first list) is kept, or the `nth` one.
//!
//! Unlike in parsing, an `append(A, B, C)` with both A and C of unknown
//! length is not an error: it is suspended (kept in the workspace, see
//! [`Workspace::suspended`]) and evaluated as soon as it is determinate,
//! i.e. at the end of a later rule application or by [`resume`] (e.g. after
//! the leaves have been unified with lexical entries).  A suspended goal is
//! evaluated when A is a closed list, or when C is a closed list and exactly
//! one split of it is consistent; a goal that cannot be satisfied any more
//! makes the operation fail.

use std::sync::Arc;

use tfs_core::{
    Clash, Handle, NodeRef, Restrictor, Store, Suspended, TypeSystem, Unifier, Workspace, WsError,
};

use crate::append::{Append, concat, split};
use crate::compile::{CGoal, Compiled};
use crate::{Grammar, GrammarError, Phase};

/// [`Suspended::kind`] of a suspended `append(A, B, C)`.
pub const SUSPENDED_APPEND: u32 = 0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyError {
    Workspace(WsError),
    UnknownRule(String),
    /// A wrong number of daughters for a rule.
    Arity {
        rule: String,
        expected: usize,
        given: usize,
    },
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyError::Workspace(e) => write!(f, "{e}"),
            ApplyError::UnknownRule(r) => write!(f, "unknown rule `{r}`"),
            ApplyError::Arity {
                rule,
                expected,
                given,
            } => write!(f, "{rule} takes {expected} daughters, {given} given"),
        }
    }
}

impl std::error::Error for ApplyError {}

impl From<WsError> for ApplyError {
    fn from(e: WsError) -> Self {
        ApplyError::Workspace(e)
    }
}

/// A grammar with a store of its own: rules loaded from a separate file
/// over the type system of another grammar (e.g. enju3-devel's inverse schemas),
/// to be applied in a workspace.
pub struct RuleSet {
    pub store: Store,
    pub grammar: Grammar,
}

impl RuleSet {
    /// Loads a rule file; it may refer to the macros of `base`.
    pub fn load(
        ts: Arc<TypeSystem>,
        src: &str,
        restrictor: &Restrictor,
        base: Option<&Grammar>,
    ) -> Result<RuleSet, GrammarError> {
        let mut store = Store::new(ts);
        let mut u = Unifier::new();
        let grammar = Grammar::load_with_macros(&mut store, &mut u, src, restrictor, base)?;
        Ok(RuleSet { store, grammar })
    }
}

impl Grammar {
    /// True if the grammar has a `root` declaration.
    pub fn has_root(&self) -> bool {
        self.root.is_some()
    }

    /// Applies the rule `rule` to the nodes `mother` and `dtrs` (left to
    /// right) of a workspace (see the module documentation), keeping the
    /// `nth` solution (from 0).  `store` is the store the grammar was
    /// loaded into.  False (and no change) if there is no such solution.
    pub fn ws_apply_rule(
        &self,
        store: &Store,
        ws: &mut Workspace,
        rule: &str,
        mother: Handle,
        dtrs: &[Handle],
        nth: usize,
    ) -> Result<bool, ApplyError> {
        let (r, args) = self.rule_args(rule, mother, dtrs)?;
        apply(
            store,
            ws,
            &r.name,
            r.compiled.get(Phase::Full),
            &args,
            nth,
            false,
        )
        .map(|(found, _)| found)
    }

    /// The unification failures met in applying the rule `rule` as
    /// [`Grammar::ws_apply_rule`] does, in the order met (several if the
    /// rule has disjunctions); the roots of their paths are the daughters
    /// (left to right) and then the mother.  Empty if the rule applies.
    /// Nothing changes.
    pub fn ws_explain_rule(
        &self,
        store: &Store,
        ws: &mut Workspace,
        rule: &str,
        mother: Handle,
        dtrs: &[Handle],
    ) -> Result<Vec<Clash>, ApplyError> {
        let (r, args) = self.rule_args(rule, mother, dtrs)?;
        explain(store, ws, &r.name, r.compiled.get(Phase::Full), &args)
    }

    fn rule_args(
        &self,
        rule: &str,
        mother: Handle,
        dtrs: &[Handle],
    ) -> Result<(&crate::Rule, Vec<Handle>), ApplyError> {
        let r = self
            .rule(rule)
            .ok_or_else(|| ApplyError::UnknownRule(rule.to_string()))?;
        if dtrs.len() != r.arity {
            return Err(ApplyError::Arity {
                rule: rule.to_string(),
                expected: r.arity,
                given: dtrs.len(),
            });
        }
        let mut args = dtrs.to_vec();
        args.push(mother);
        Ok((r, args))
    }

    /// Unifies a node with the root condition (always true without a `root`
    /// declaration), keeping the `nth` solution.  False (and no change) if
    /// there is no such solution.
    pub fn ws_apply_root(
        &self,
        store: &Store,
        ws: &mut Workspace,
        sign: Handle,
        nth: usize,
    ) -> Result<bool, ApplyError> {
        match &self.root {
            None => {
                ws.node_ref(sign)?;
                Ok(nth == 0)
            }
            Some(root) => apply(
                store,
                ws,
                "root",
                root.get(Phase::Full),
                &[sign],
                nth,
                false,
            )
            .map(|(found, _)| found),
        }
    }

    /// The unification failures met in applying the root condition to a
    /// node (the root of their paths), as [`Grammar::ws_explain_rule`].
    pub fn ws_explain_root(
        &self,
        store: &Store,
        ws: &mut Workspace,
        sign: Handle,
    ) -> Result<Vec<Clash>, ApplyError> {
        match &self.root {
            None => Ok(Vec::new()),
            Some(root) => explain(store, ws, "root", root.get(Phase::Full), &[sign]),
        }
    }

    /// True if a node satisfies the root condition; nothing changes.
    pub fn ws_is_root(
        &self,
        store: &Store,
        ws: &mut Workspace,
        sign: Handle,
    ) -> Result<bool, ApplyError> {
        let m = ws.mark();
        let r = self.ws_apply_root(store, ws, sign, 0);
        ws.undo(m)?;
        ws.release(m)?;
        r
    }
}

/// Evaluates the suspended goals of a workspace that are determinate (see
/// the module documentation).  False (and no change) if one of them fails.
pub fn resume(ws: &mut Workspace) -> bool {
    let r = ws.attempt(|ws| {
        let mut pending = ws.suspended().to_vec();
        let ok = ws.with_unifier(|s, u| resume_in(u, s, &mut pending));
        if ok {
            ws.set_suspended(pending);
        }
        Ok::<_, ()>(ok.then_some(()))
    });
    matches!(r, Ok(Some(())))
}

/// Applies a rule, keeping the `nth` solution; with `diagnose`, also gives
/// the unification failures met (see [`Grammar::ws_explain_rule`]).
fn apply(
    store: &Store,
    ws: &mut Workspace,
    origin: &str,
    c: &Compiled,
    args: &[Handle],
    nth: usize,
    diagnose: bool,
) -> Result<(bool, Vec<Clash>), ApplyError> {
    let nodes = args
        .iter()
        .map(|&h| ws.node_ref(h))
        .collect::<Result<Vec<_>, _>>()?;
    let mut clashes = Vec::new();
    let r = ws.attempt(|ws| {
        let mut roots = c.params.clone();
        for g in &c.goals {
            g.nodes(&mut roots);
        }
        let imported = ws.import_all(store, &roots)?;
        let (params, rest) = imported.split_at(c.params.len());
        let mut it = rest.iter().copied();
        let goals: Vec<CGoal<NodeRef>> = c
            .goals
            .iter()
            .map(|g| g.map(|_| it.next().unwrap()))
            .collect();
        let mut st = Search {
            origin: origin.into(),
            skip: nth,
            pending: ws.suspended().to_vec(),
        };
        let found = ws.with_unifier(|s, u| {
            if diagnose {
                u.diagnose(nodes.clone());
            }
            let found = params.iter().zip(&nodes).all(|(&p, &n)| u.unify(s, p, n))
                && search(u, s, &goals, &mut st);
            clashes = u.take_clashes();
            found
        });
        if found {
            ws.set_suspended(st.pending);
        }
        Ok::<_, ApplyError>(found.then_some(()))
    })?;
    Ok((r.is_some(), clashes))
}

/// The unification failures of applying a rule; nothing changes.
fn explain(
    store: &Store,
    ws: &mut Workspace,
    origin: &str,
    c: &Compiled,
    args: &[Handle],
) -> Result<Vec<Clash>, ApplyError> {
    let m = ws.mark();
    let r = apply(store, ws, origin, c, args, 0, true);
    ws.undo(m)?;
    ws.release(m)?;
    let (found, clashes) = r?;
    Ok(if found { Vec::new() } else { clashes })
}

struct Search {
    origin: Arc<str>,
    /// Solutions still to skip.
    skip: usize,
    /// The suspended goals (those of the workspace and of this search).
    pending: Vec<Suspended>,
}

/// Finds a solution of the goals and keeps its state (true), or leaves the
/// unifier as it was (false; except at the top level, where the caller
/// undoes everything).
fn search(u: &mut Unifier, s: &Store, goals: &[CGoal<NodeRef>], st: &mut Search) -> bool {
    let Some((goal, rest)) = goals.split_first() else {
        let saved = st.pending.clone();
        if resume_in(u, s, &mut st.pending) {
            if st.skip == 0 {
                return true;
            }
            st.skip -= 1;
        }
        st.pending = saved;
        return false;
    };
    match goal {
        CGoal::Disj(alts) => alts.iter().any(|links| {
            branch(u, s, rest, st, |u, s| {
                links.iter().all(|&(p, d)| u.unify(s, p, d))
            })
        }),
        &CGoal::Append(a, b, c) => match Append::of(u, s, a, c) {
            Append::Fails => false,
            Append::Concat(items) => branch(u, s, rest, st, |u, s| concat(u, s, &items, b, c)),
            Append::Splits(items) => (0..=items.len())
                .any(|k| branch(u, s, rest, st, |u, s| split(u, s, a, b, &items, k))),
            Append::Open => {
                st.pending.push(Suspended {
                    kind: SUSPENDED_APPEND,
                    origin: st.origin.clone(),
                    args: vec![a, b, c],
                });
                let found = search(u, s, rest, st);
                if !found {
                    st.pending.pop();
                }
                found
            }
        },
    }
}

/// Applies `step` under a checkpoint and searches the rest; keeps the state
/// on success, undoes everything otherwise.
fn branch(
    u: &mut Unifier,
    s: &Store,
    rest: &[CGoal<NodeRef>],
    st: &mut Search,
    step: impl FnOnce(&mut Unifier, &Store) -> bool,
) -> bool {
    let cp = u.checkpoint();
    let found = step(u, s) && search(u, s, rest, st);
    if !found {
        u.rollback(&cp);
    }
    u.release(cp);
    found
}

/// Evaluates the determinate suspended appends until none is left; false
/// if one fails (the unifier's changes are then the caller's to undo).
fn resume_in(u: &mut Unifier, s: &Store, pending: &mut Vec<Suspended>) -> bool {
    loop {
        let mut progress = false;
        let mut i = 0;
        while i < pending.len() {
            let g = &pending[i];
            if g.kind != SUSPENDED_APPEND {
                i += 1;
                continue;
            }
            let [a, b, c] = [g.args[0], g.args[1], g.args[2]];
            let done = match Append::of(u, s, a, c) {
                Append::Fails => return false,
                Append::Concat(items) => {
                    if !concat(u, s, &items, b, c) {
                        return false;
                    }
                    true
                }
                Append::Open => false,
                Append::Splits(items) => {
                    let ok: Vec<usize> = (0..=items.len())
                        .filter(|&k| {
                            let cp = u.checkpoint();
                            let ok = split(u, s, a, b, &items, k);
                            u.rollback(&cp);
                            u.release(cp);
                            ok
                        })
                        .collect();
                    match ok[..] {
                        [] => return false,
                        [k] => {
                            if !split(u, s, a, b, &items, k) {
                                return false;
                            }
                            true
                        }
                        _ => false,
                    }
                }
            };
            if done {
                pending.remove(i);
                progress = true;
            } else {
                i += 1;
            }
        }
        if !progress {
            return true;
        }
    }
}
