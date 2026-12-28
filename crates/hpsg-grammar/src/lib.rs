//! Grammar layer: rules and the root condition, compiled from a grammar file
//! into typed feature structures, and their application.
//!
//! The parser only relies on the declaration forms (`binary_rule`,
//! `unary_rule`, `root`), never on feature or type names of a particular
//! grammar.  See `docs/grammar-format.md`.

mod append;
mod compile;
pub mod syntax;
mod workspace;

use std::fmt;

use rustc_hash::FxHashMap;

use append::Append;
use compile::{CGoal, Compiled, Macros};
use tfs_core::{FsPtr, NodeRef, Restrictor, Store, Unifier};

pub use syntax::{Decl, DeclKind, parse_grammar};
pub use workspace::{ApplyError, RuleSet, SUSPENDED_APPEND, resume};

/// Which version of the grammar to use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    /// Parsing: the restricted features are absent, and goals that only
    /// concern them are not evaluated.
    Parse,
    /// Semantic construction along a parse tree: everything is evaluated.
    Full,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrammarError {
    pub line: u32,
    pub col: u32,
    pub message: String,
}

impl fmt::Display for GrammarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.message)
    }
}

impl std::error::Error for GrammarError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EvalError {
    /// `append(A, B, C)` with both A and C of unknown length.
    AppendUninstantiated { rule: String },
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EvalError::AppendUninstantiated { rule } => {
                write!(
                    f,
                    "{rule}: append/3 called with the first and third arguments of unknown length"
                )
            }
        }
    }
}

impl std::error::Error for EvalError {}

/// A compiled declaration in both phases.
#[derive(Clone, Debug)]
struct Both {
    full: Compiled,
    parse: Compiled,
}

impl Both {
    fn get(&self, phase: Phase) -> &Compiled {
        match phase {
            Phase::Parse => &self.parse,
            Phase::Full => &self.full,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub name: String,
    /// Number of daughters (1 or 2).
    pub arity: usize,
    compiled: Both,
}

impl Rule {
    /// The daughter nodes, left to right, in the rule's stored structure.
    pub fn daughters(&self, phase: Phase) -> &[FsPtr] {
        let c = self.compiled.get(phase);
        &c.params[..self.arity]
    }

    /// The mother node in the rule's stored structure.
    pub fn mother(&self, phase: Phase) -> FsPtr {
        self.compiled.get(phase).params[self.arity]
    }

    /// The whole stored rule (a list whose first elements are the
    /// daughters and the mother).
    pub fn structure(&self, phase: Phase) -> FsPtr {
        self.compiled.get(phase).fs
    }
}

/// A binary rule with its left daughter unified in (see
/// [`Grammar::activate`]).
#[derive(Clone, Debug)]
pub struct Active<'g> {
    rule: &'g Rule,
    compiled: Compiled,
}

impl Active<'_> {
    /// The right daughter node of the active edge.
    pub fn right(&self) -> FsPtr {
        self.compiled.params[1]
    }
}

/// The largest number of rules: the parser numbers them in 16 bits.
pub const MAX_RULES: usize = 1 << 16;

/// A compiled grammar.  Its feature structures live in the store it was
/// loaded into.
#[derive(Clone, Debug)]
pub struct Grammar {
    rules: Vec<Rule>,
    /// The index of each rule by its name.
    by_name: FxHashMap<String, usize>,
    root: Option<Both>,
    /// The macro definitions (for rule files using this grammar's macros).
    macros: Vec<syntax::MacroDef>,
}

impl Grammar {
    /// Parses and compiles a grammar file.  `restrictor` gives the features
    /// removed while parsing.
    pub fn load(
        store: &mut Store,
        u: &mut Unifier,
        src: &str,
        restrictor: &Restrictor,
    ) -> Result<Grammar, GrammarError> {
        Self::load_with_macros(store, u, src, restrictor, None)
    }

    /// [`Grammar::load`], where the file may also refer to the macros of
    /// `base` (its own definitions take precedence).
    pub fn load_with_macros(
        store: &mut Store,
        u: &mut Unifier,
        src: &str,
        restrictor: &Restrictor,
        base: Option<&Grammar>,
    ) -> Result<Grammar, GrammarError> {
        tfs_text::with_stack(|| Self::load_in(store, u, src, restrictor, base))
    }

    fn load_in(
        store: &mut Store,
        u: &mut Unifier,
        src: &str,
        restrictor: &Restrictor,
        base: Option<&Grammar>,
    ) -> Result<Grammar, GrammarError> {
        let syntax = parse_grammar(src).map_err(|e| GrammarError {
            line: e.line,
            col: e.col,
            message: e.message,
        })?;
        let base_macros = base.map_or(&[][..], |g| &g.macros);
        let mut macros = Macros::new(&syntax.macros, base_macros)?;
        let mut rules = Vec::new();
        let mut root = None;
        for decl in &syntax.decls {
            let full = compile::compile(store, u, decl, &mut macros)?;
            let parse = compile::restrict(store, u, &full, restrictor);
            let both = Both { full, parse };
            match decl.kind {
                DeclKind::Root => {
                    if root.replace(both).is_some() {
                        return Err(GrammarError {
                            line: decl.line,
                            col: decl.col,
                            message: "root is declared twice".into(),
                        });
                    }
                }
                kind => {
                    if rules.len() == MAX_RULES {
                        return Err(GrammarError {
                            line: decl.line,
                            col: decl.col,
                            message: format!("more than {MAX_RULES} rules"),
                        });
                    }
                    if rules.iter().any(|r: &Rule| r.name == decl.name) {
                        return Err(GrammarError {
                            line: decl.line,
                            col: decl.col,
                            message: format!("rule `{}` is declared twice", decl.name),
                        });
                    }
                    let arity = if kind == DeclKind::Binary { 2 } else { 1 };
                    rules.push(Rule {
                        name: decl.name.clone(),
                        arity,
                        compiled: both,
                    });
                }
            }
        }
        let mut all_macros = syntax.macros.clone();
        all_macros.extend(
            base_macros
                .iter()
                .filter(|b| syntax.macros.iter().all(|d| d.name != b.name))
                .cloned(),
        );
        let by_name = (rules.iter().enumerate())
            .map(|(i, r)| (r.name.clone(), i))
            .collect();
        Ok(Grammar {
            rules,
            by_name,
            root,
            macros: all_macros,
        })
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn rule(&self, name: &str) -> Option<&Rule> {
        self.rule_index(name).map(|i| &self.rules[i])
    }

    /// The index of a rule in [`Grammar::rules`] (a rule number of the
    /// parser's charts and forests, under [`MAX_RULES`]).
    pub fn rule_index(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    /// Applies a rule to daughters (left to right) and stores every mother
    /// it yields (one per solution of its disjunctive goals).  The mothers
    /// are written one after another at the end of the store.
    ///
    /// Panics if the number of daughters is not the rule's arity.
    pub fn apply(
        &self,
        u: &mut Unifier,
        store: &mut Store,
        rule: &Rule,
        phase: Phase,
        dtrs: &[FsPtr],
    ) -> Result<Vec<FsPtr>, EvalError> {
        assert_eq!(
            dtrs.len(),
            rule.arity,
            "wrong number of daughters for {}",
            rule.name
        );
        let c = rule.compiled.get(phase);
        u.reset(store);
        for (&d, &x) in c.params.iter().zip(dtrs) {
            if !u.unify(store, d.into(), x.into()) {
                return Ok(Vec::new());
            }
        }
        let mother = c.params[rule.arity];
        let mut out = Vec::new();
        solve(u, store, &rule.name, &c.goals, &mut |u, store| {
            out.push(u.copy_out(store, mother.into()));
            true
        })?;
        Ok(out)
    }

    /// Unifies the left daughter of a binary rule and stores the result (an
    /// active edge), or returns `None` if they do not unify.  Its right
    /// daughter can be quick-checked against candidates before
    /// [`Grammar::complete`].
    ///
    /// Panics if the rule is not binary.
    pub fn activate<'g>(
        &self,
        u: &mut Unifier,
        store: &mut Store,
        rule: &'g Rule,
        phase: Phase,
        left: FsPtr,
    ) -> Option<Active<'g>> {
        assert_eq!(rule.arity, 2, "{} is not a binary rule", rule.name);
        let c = rule.compiled.get(phase);
        u.reset(store);
        if !u.unify(store, c.params[0].into(), left.into()) {
            return None;
        }
        let fs = u.copy_out(store, c.fs.into());
        Some(Active {
            rule,
            compiled: compile::read_back(store, fs, c.params.len(), &c.shapes()),
        })
    }

    /// Unifies the right daughter into an active edge and stores every
    /// mother it yields, like [`Grammar::apply`].
    pub fn complete(
        &self,
        u: &mut Unifier,
        store: &mut Store,
        active: &Active<'_>,
        right: FsPtr,
    ) -> Result<Vec<FsPtr>, EvalError> {
        let c = &active.compiled;
        u.reset(store);
        if !u.unify(store, c.params[1].into(), right.into()) {
            return Ok(Vec::new());
        }
        let mother = c.params[2];
        let mut out = Vec::new();
        solve(u, store, &active.rule.name, &c.goals, &mut |u, store| {
            out.push(u.copy_out(store, mother.into()));
            true
        })?;
        Ok(out)
    }

    /// True if the sign satisfies the root condition (always true without a
    /// `root` declaration).
    pub fn is_root(
        &self,
        u: &mut Unifier,
        store: &mut Store,
        phase: Phase,
        sign: FsPtr,
    ) -> Result<bool, EvalError> {
        let Some(root) = &self.root else {
            return Ok(true);
        };
        let c = root.get(phase);
        u.reset(store);
        if !u.unify(store, c.params[0].into(), sign.into()) {
            return Ok(false);
        }
        let mut found = false;
        solve(u, store, "root", &c.goals, &mut |_, _| {
            found = true;
            false
        })?;
        Ok(found)
    }
}

/// Enumerates the solutions of the remaining goals, calling `on_solution`
/// for each (in the unifier's state for that solution).  Returns false if
/// `on_solution` asked to stop.
fn solve(
    u: &mut Unifier,
    store: &mut Store,
    rule: &str,
    goals: &[CGoal],
    on_solution: &mut dyn FnMut(&mut Unifier, &mut Store) -> bool,
) -> Result<bool, EvalError> {
    let Some((goal, rest)) = goals.split_first() else {
        return Ok(on_solution(u, store));
    };
    match goal {
        CGoal::Disj(alts) => {
            for links in alts {
                if !try_branch(u, store, rule, rest, on_solution, |u, store| {
                    links
                        .iter()
                        .all(|&(p, s)| u.unify(store, p.into(), s.into()))
                })? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        CGoal::Append(a, b, c) => {
            let (a, b, c): (NodeRef, NodeRef, NodeRef) = ((*a).into(), (*b).into(), (*c).into());
            match Append::of(u, store, a, c) {
                Append::Fails => Ok(true),
                Append::Concat(items) => try_branch(u, store, rule, rest, on_solution, |u, s| {
                    append::concat(u, s, &items, b, c)
                }),
                Append::Splits(items) => {
                    for k in 0..=items.len() {
                        let ok = try_branch(u, store, rule, rest, on_solution, |u, s| {
                            append::split(u, s, a, b, &items, k)
                        })?;
                        if !ok {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                Append::Open => Err(EvalError::AppendUninstantiated {
                    rule: rule.to_string(),
                }),
            }
        }
    }
}

/// Applies `step` under a checkpoint and, if it succeeds, solves the rest;
/// then undoes everything.
fn try_branch(
    u: &mut Unifier,
    store: &mut Store,
    rule: &str,
    rest: &[CGoal],
    on_solution: &mut dyn FnMut(&mut Unifier, &mut Store) -> bool,
    step: impl FnOnce(&mut Unifier, &Store) -> bool,
) -> Result<bool, EvalError> {
    let cp = u.checkpoint();
    let result = if step(u, store) {
        solve(u, store, rule, rest, on_solution)
    } else {
        Ok(true)
    };
    u.rollback(&cp);
    u.release(cp);
    result
}
