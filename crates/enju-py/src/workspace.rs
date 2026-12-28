//! Python classes `Workspace` and `FeatureStructure`: a mutable workspace of
//! feature structures over a grammar's type system, or over a type system
//! alone (`TypeSystem`, without the grammar's templates and rules; see
//! [`tfs_core::workspace`]), and its feature structures, each given by its
//! root node.
//!
//! ```python
//! ws = enju_parser.Workspace(grammar)
//! s = ws.fs(r"SYNSEM\LOCAL\CAT\(HEAD\hpsg_verb & VAL\SUBJ\none)")
//! s.features()                 # [("PHON", fs), ("SYNSEM", fs), ...]
//! head = s.get(r"SYNSEM\LOCAL\CAT\HEAD")
//! head.type                    # "hpsg_verb"
//! m = ws.mark()
//! if not s.unify_path(r"SYNSEM\LOCAL\CAT\VAL\COMPS", "[$X]", {"X": x}):
//!     ...                      # nothing changed
//! ws.undo(m)                   # back to the mark
//! with ws.attempt() as a:      # undone if the block fails or raises
//!     if not s.unify(t):
//!         a.fail()
//! ```
//!
//! Rules and the root condition of the grammar, or of a rule file loaded
//! with `ws.load_rules(path)` (e.g. inverse schemas), can be applied to
//! feature structures (see [`hpsg_grammar::Grammar::ws_apply_rule`]):
//!
//! ```python
//! root = ws.new("bot")
//! ws.apply_root(root)
//! left, right = ws.new("bot"), ws.new("bot")
//! ws.apply_rule("subj_head_schema", root, [left, right])   # first solution
//! inverse = ws.load_rules("inverse.tfs")
//! ws.apply_rule("subj_head_schema", root, [left, right], rules=inverse, nth=1)
//! ...                          # unify the leaves with templates
//! ws.resume()                  # evaluate the suspended appends
//! ```
//!
//! Paths and descriptions use the text syntax of tfs-text.  A value
//! argument is a feature structure or a description.  A feature structure
//! is a handle of the workspace (`fs.handle`, an int; `ws.node(handle)` is
//! the feature structure again): it denotes the current node, so after
//! `a.unify(b)`, `a == b`.  Feature structures are not hashable (unification
//! changes which ones are equal); key dicts by `fs.handle`.  Bad handles,
//! marks, paths, descriptions and types, and feature structures of another
//! workspace raise `ValueError`; a unification failure gives False (or
//! None) and changes nothing.

use std::collections::HashMap;
use std::sync::Arc;

use hpsg_grammar::{Grammar as RuleGrammar, RuleSet};
use hpsg_parser::Package;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyString;
use tfs_core::{Atom, Clash, Handle, Mark, Step, Store, TypeId, Workspace as Ws};
use tfs_text::workspace::{node_from_desc, node_to_string, overwrite_desc, unify_path_desc};
use tfs_text::{format_path, parse_path};

use crate::Grammar;
use crate::types::TypeSystem;

fn value_error(e: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(e.to_string())
}

/// A feature structure or a description.
enum Value<'py> {
    Fs(Bound<'py, FeatureStructure>),
    Desc(Bound<'py, PyString>),
}

// By hand rather than derived: a derived extraction makes an error for each
// variant it does not match, which costs more than the call itself.
impl<'py> FromPyObject<'py> for Value<'py> {
    fn extract_bound(ob: &Bound<'py, PyAny>) -> PyResult<Self> {
        if let Ok(s) = ob.downcast::<PyString>() {
            return Ok(Value::Desc(s.clone()));
        }
        match ob.downcast::<FeatureStructure>() {
            Ok(f) => Ok(Value::Fs(f.clone())),
            Err(_) => Err(PyTypeError::new_err("a FeatureStructure or a description")),
        }
    }
}

/// The variables of a description: names to feature structures.
type Vars<'py> = Option<HashMap<String, PyRef<'py, FeatureStructure>>>;

/// A unification failure for Python: (root, path, value, value).
type ClashTuple = (Option<usize>, String, String, String);

/// A feature structure workspace.
#[pyclass]
pub struct Workspace {
    pub(crate) ws: Ws,
    /// The grammar (None for a workspace over a type system alone).
    pkg: Option<Arc<Package>>,
}

impl Workspace {
    /// The grammar, for its templates and rules.
    fn grammar(&self) -> PyResult<Arc<Package>> {
        self.pkg.clone().ok_or_else(|| {
            value_error("a workspace over a type system alone has no templates or rules")
        })
    }

    fn path(&self, p: &str) -> PyResult<Vec<Step>> {
        parse_path(self.ws.type_system(), p).map_err(value_error)
    }

    fn type_id(&self, name: &str) -> PyResult<TypeId> {
        self.ws
            .type_system()
            .type_id(name)
            .ok_or_else(|| value_error(format!("unknown type `{name}`")))
    }

    fn parse_rules_at(&self, src: &str, path: &str) -> PyResult<Rules> {
        let rules = self
            .grammar()?
            .load_rules(src)
            .map_err(|e| value_error(format!("{path}:{e}")))?;
        Ok(Rules {
            rules: Arc::new(rules),
        })
    }

    fn type_name(&self, t: TypeId) -> String {
        self.ws.type_system().type_name(t).to_string()
    }

    fn clash_tuples(&self, clashes: Vec<Clash>) -> Vec<ClashTuple> {
        let ts = self.ws.type_system();
        clashes
            .into_iter()
            .map(|c| {
                let (root, path) = match c.at {
                    Some((r, p)) => (Some(r), format_path(ts, &p)),
                    None => (None, String::new()),
                };
                (root, path, c.left, c.right)
            })
            .collect()
    }
}

/// The feature structure of a handle of the workspace.
pub(crate) fn fs_of(ws: &Bound<'_, Workspace>, h: Handle) -> FeatureStructure {
    FeatureStructure {
        ws: ws.clone().unbind(),
        h,
    }
}

/// The handles of feature structures, which must be of `ws`.
fn handles(ws: &Py<Workspace>, fss: &[PyRef<'_, FeatureStructure>]) -> PyResult<Vec<Handle>> {
    fss.iter().map(|f| f.handle_in(ws)).collect()
}

/// The variables of a description, which must be of `ws`.
fn vars_of<'a>(ws: &Py<Workspace>, vars: &'a Vars<'_>) -> PyResult<Vec<(&'a str, Handle)>> {
    vars.iter()
        .flatten()
        .map(|(k, v)| Ok((k.as_str(), v.handle_in(ws)?)))
        .collect()
}

/// A set of rules loaded from a separate rule file (`Workspace.load_rules`),
/// over the grammar's types and macros.
#[pyclass(frozen)]
pub struct Rules {
    rules: Arc<RuleSet>,
}

#[pymethods]
impl Rules {
    /// The names of the rules (of `arity` daughters if given), in the order
    /// of the file.
    #[pyo3(signature = (arity = None))]
    fn rule_names(&self, arity: Option<usize>) -> Vec<String> {
        (self.rules.grammar.rules().iter())
            .filter(|r| arity.is_none_or(|a| r.arity == a))
            .map(|r| r.name.clone())
            .collect()
    }

    /// True if the file has a root condition.
    fn has_root(&self) -> bool {
        self.rules.grammar.has_root()
    }
}

/// The store and the grammar of a rule set, or of the package.
fn select<'a>(
    pkg: &'a Package,
    rules: &'a Option<PyRef<'_, Rules>>,
) -> (&'a Store, &'a RuleGrammar) {
    match rules {
        Some(r) => (&r.rules.store, &r.rules.grammar),
        None => (&pkg.store, &pkg.grammar),
    }
}

#[pymethods]
impl Workspace {
    /// A workspace over a grammar's types (with its templates and rules), or
    /// over a type system alone (a `Grammar` or a `TypeSystem`).
    #[new]
    fn new(types: &Bound<'_, PyAny>) -> PyResult<Self> {
        if let Ok(g) = types.downcast::<Grammar>() {
            let pkg = g.get().pkg.clone();
            return Ok(Workspace {
                ws: Ws::new(pkg.ts.clone()),
                pkg: Some(pkg),
            });
        }
        let ts = types
            .downcast::<TypeSystem>()
            .map_err(|_| value_error("a Grammar or a TypeSystem"))?;
        Ok(Workspace {
            ws: Ws::new(ts.get().ts.clone()),
            pkg: None,
        })
    }

    /// The type system of the workspace.
    #[getter]
    fn type_system(&self) -> TypeSystem {
        TypeSystem {
            ts: self.ws.type_system().clone(),
        }
    }

    /// A new feature structure of a type.
    #[pyo3(name = "new")]
    fn new_node(slf: &Bound<'_, Self>, type_name: &str) -> PyResult<FeatureStructure> {
        let mut w = slf.try_borrow_mut()?;
        let t = w.type_id(type_name)?;
        let h = w.ws.new_node(t);
        Ok(fs_of(slf, h))
    }

    /// A new feature structure from a description whose variables (`$X`)
    /// in `vars` (a dict from names to feature structures) denote those
    /// feature structures.  ValueError also if the description cannot be
    /// satisfied.
    #[pyo3(signature = (desc, vars = None))]
    fn fs(slf: &Bound<'_, Self>, desc: &str, vars: Vars<'_>) -> PyResult<FeatureStructure> {
        let vars = vars_of(slf.as_unbound(), &vars)?;
        let h = node_from_desc(&mut slf.try_borrow_mut()?.ws, desc, &vars).map_err(value_error)?;
        match h {
            Some(h) => Ok(fs_of(slf, h)),
            None => Err(value_error(format!("inconsistent description: {desc}"))),
        }
    }

    /// A copy of a lexical template of the grammar.
    fn template(slf: &Bound<'_, Self>, name: &str) -> PyResult<FeatureStructure> {
        let mut w = slf.try_borrow_mut()?;
        let pkg = w.grammar()?;
        let id = pkg
            .template_id(name)
            .ok_or_else(|| value_error(format!("unknown template `{name}`")))?;
        let h =
            w.ws.import(&pkg.store, pkg.template(id))
                .map_err(value_error)?;
        Ok(fs_of(slf, h))
    }

    /// The feature structure of a handle (`fs.handle`).
    fn node(slf: &Bound<'_, Self>, handle: u64) -> PyResult<FeatureStructure> {
        let h = Handle::from_bits(handle);
        slf.try_borrow()?.ws.node_ref(h).map_err(value_error)?;
        Ok(fs_of(slf, h))
    }

    /// Marks the current state (marks nest).
    fn mark(&mut self) -> u64 {
        self.ws.mark().0
    }

    /// Returns to the state of a mark; feature structures and marks made
    /// since become invalid.
    fn undo(&mut self, m: u64) -> PyResult<()> {
        self.ws.undo(Mark(m)).map_err(value_error)
    }

    /// Forgets a mark (and those made after it), keeping the current state.
    fn release(&mut self, m: u64) -> PyResult<()> {
        self.ws.release(Mark(m)).map_err(value_error)
    }

    /// A context manager that undoes all changes made in its block if the
    /// block raises an exception or calls `fail()` on it, and keeps them
    /// otherwise (`mark`, then `undo` or `release`):
    ///
    /// ```python
    /// with ws.attempt() as a:
    ///     if not (x.unify(y) and x.unify_path(path, desc)):
    ///         a.fail()
    /// if a.failed: ...
    /// ```
    fn attempt(slf: Bound<'_, Self>) -> PyResult<Attempt> {
        let mark = slf.try_borrow_mut()?.ws.mark();
        Ok(Attempt {
            ws: slf.unbind(),
            mark,
            failed: false,
        })
    }

    /// Loads a rule file (the format of grammar.tfs; it may use the
    /// grammar's macros) for `apply_rule(..., rules=...)`.
    fn load_rules(&self, path: &str) -> PyResult<Rules> {
        let src = std::fs::read_to_string(path).map_err(|e| value_error(format!("{path}: {e}")))?;
        self.parse_rules_at(&src, path)
    }

    /// Like `load_rules`, from the text of a rule file.
    fn parse_rules(&self, source: &str) -> PyResult<Rules> {
        self.parse_rules_at(source, "<rules>")
    }

    /// Unifies the mother and daughters (left to right) with a rule (of the
    /// grammar, or of `rules`) in the full phase and evaluates its goals,
    /// keeping the `nth` solution (from 0).  False (and no change) if there
    /// is none.  An append of two lists of unknown length is suspended (see
    /// `resume`).
    #[pyo3(signature = (rule, mother, daughters, rules = None, nth = 0))]
    fn apply_rule(
        slf: &Bound<'_, Self>,
        rule: &str,
        mother: PyRef<'_, FeatureStructure>,
        daughters: Vec<PyRef<'_, FeatureStructure>>,
        rules: Option<PyRef<'_, Rules>>,
        nth: usize,
    ) -> PyResult<bool> {
        let m = mother.handle_in(slf.as_unbound())?;
        let dtrs = handles(slf.as_unbound(), &daughters)?;
        let mut w = slf.try_borrow_mut()?;
        let pkg = w.grammar()?;
        let (store, g) = select(&pkg, &rules);
        g.ws_apply_rule(store, &mut w.ws, rule, m, &dtrs, nth)
            .map_err(value_error)
    }

    /// Unifies a feature structure with the root condition (of the grammar,
    /// or of `rules`), keeping the `nth` solution.  False (and no change) if
    /// there is none.
    #[pyo3(signature = (fs, rules = None, nth = 0))]
    fn apply_root(
        slf: &Bound<'_, Self>,
        fs: PyRef<'_, FeatureStructure>,
        rules: Option<PyRef<'_, Rules>>,
        nth: usize,
    ) -> PyResult<bool> {
        let h = fs.handle_in(slf.as_unbound())?;
        let mut w = slf.try_borrow_mut()?;
        let pkg = w.grammar()?;
        let (store, g) = select(&pkg, &rules);
        g.ws_apply_root(store, &mut w.ws, h, nth)
            .map_err(value_error)
    }

    /// Why `apply_rule` fails: the unification failures met in applying
    /// the rule, in the order met (several if the rule has disjunctions), as
    /// (root, path, value, value): the root of the path is an index into
    /// the daughters followed by the mother (None if the values cannot be
    /// reached from them), the values are types or atoms.  Empty if the
    /// rule applies.  Nothing changes.
    #[pyo3(signature = (rule, mother, daughters, rules = None))]
    fn explain_rule(
        slf: &Bound<'_, Self>,
        rule: &str,
        mother: PyRef<'_, FeatureStructure>,
        daughters: Vec<PyRef<'_, FeatureStructure>>,
        rules: Option<PyRef<'_, Rules>>,
    ) -> PyResult<Vec<ClashTuple>> {
        let m = mother.handle_in(slf.as_unbound())?;
        let dtrs = handles(slf.as_unbound(), &daughters)?;
        let mut w = slf.try_borrow_mut()?;
        let pkg = w.grammar()?;
        let (store, g) = select(&pkg, &rules);
        let clashes = g
            .ws_explain_rule(store, &mut w.ws, rule, m, &dtrs)
            .map_err(value_error)?;
        Ok(w.clash_tuples(clashes))
    }

    /// Why `apply_root` fails, as `explain_rule` (the root of the paths is
    /// the feature structure, 0).
    #[pyo3(signature = (fs, rules = None))]
    fn explain_root(
        slf: &Bound<'_, Self>,
        fs: PyRef<'_, FeatureStructure>,
        rules: Option<PyRef<'_, Rules>>,
    ) -> PyResult<Vec<ClashTuple>> {
        let h = fs.handle_in(slf.as_unbound())?;
        let mut w = slf.try_borrow_mut()?;
        let pkg = w.grammar()?;
        let (store, g) = select(&pkg, &rules);
        let clashes = g
            .ws_explain_root(store, &mut w.ws, h)
            .map_err(value_error)?;
        Ok(w.clash_tuples(clashes))
    }

    /// True if a feature structure satisfies the root condition; nothing
    /// changes.
    #[pyo3(signature = (fs, rules = None))]
    fn is_root(
        slf: &Bound<'_, Self>,
        fs: PyRef<'_, FeatureStructure>,
        rules: Option<PyRef<'_, Rules>>,
    ) -> PyResult<bool> {
        let h = fs.handle_in(slf.as_unbound())?;
        let mut w = slf.try_borrow_mut()?;
        let pkg = w.grammar()?;
        let (store, g) = select(&pkg, &rules);
        g.ws_is_root(store, &mut w.ws, h).map_err(value_error)
    }

    /// Evaluates the suspended goals that have become determinate.  False
    /// (and no change) if one of them fails.
    fn resume(&mut self) -> bool {
        hpsg_grammar::resume(&mut self.ws)
    }

    /// The suspended goals: (rule name, [A, B, C]) of each `append(A, B, C)`.
    fn suspended(slf: &Bound<'_, Self>) -> PyResult<Vec<(String, Vec<FeatureStructure>)>> {
        let mut w = slf.try_borrow_mut()?;
        let goals = w.ws.suspended().to_vec();
        Ok(goals
            .into_iter()
            .map(|g| {
                let fss = g.args.iter().map(|&n| fs_of(slf, w.ws.adopt(n))).collect();
                (g.origin.to_string(), fss)
            })
            .collect())
    }

    /// Number of handles made (and still valid).
    fn __len__(&self) -> usize {
        self.ws.num_handles()
    }
}

/// A feature structure of a workspace, given by its root node.
#[pyclass(frozen)]
pub struct FeatureStructure {
    ws: Py<Workspace>,
    h: Handle,
}

impl FeatureStructure {
    /// The handle, checking that the feature structure is of `ws`.
    fn handle_in(&self, ws: &Py<Workspace>) -> PyResult<Handle> {
        if self.ws.is(ws) {
            Ok(self.h)
        } else {
            Err(value_error("a feature structure of another workspace"))
        }
    }

    /// The feature structure of a handle of the same workspace.
    fn with_handle(&self, py: Python<'_>, h: Handle) -> FeatureStructure {
        FeatureStructure {
            ws: self.ws.clone_ref(py),
            h,
        }
    }

    /// Runs `f` on the workspace with the path parsed.
    fn at_path<R>(
        &self,
        py: Python<'_>,
        path: &str,
        f: impl FnOnce(&mut Ws, Handle, &[Step]) -> PyResult<R>,
    ) -> PyResult<R> {
        let mut w = self.ws.bind(py).try_borrow_mut()?;
        let p = w.path(path)?;
        f(&mut w.ws, self.h, &p)
    }
}

#[pymethods]
impl FeatureStructure {
    /// Feature structures are not hashable (see the module).
    #[classattr]
    const __hash__: Option<Py<PyAny>> = None;

    /// The workspace.
    #[getter]
    fn workspace(&self, py: Python<'_>) -> Py<Workspace> {
        self.ws.clone_ref(py)
    }

    /// The handle of the root node in the workspace (an int).
    #[getter]
    fn handle(&self) -> u64 {
        self.h.to_bits()
    }

    /// The name of the type (`list`, `string`, ... for lists and atoms).
    #[getter]
    fn r#type(&self, py: Python<'_>) -> PyResult<String> {
        let w = self.ws.bind(py).try_borrow()?;
        let t = w.ws.type_of(self.h).map_err(value_error)?;
        Ok(w.type_name(t))
    }

    /// The value of a string, integer or float, otherwise None.
    #[getter]
    fn value<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyAny>>> {
        let w = self.ws.bind(py).try_borrow()?;
        Ok(match w.ws.atom(self.h).map_err(value_error)? {
            Some(Atom::String(s)) => Some(s.into_pyobject(py)?.into_any()),
            Some(Atom::Int(i)) => Some(i.into_pyobject(py)?.into_any()),
            Some(Atom::Float(f)) => Some((f as f64).into_pyobject(py)?.into_any()),
            None => None,
        })
    }

    /// True if the type is `general` or one of its subtypes.
    fn is_subtype(&self, py: Python<'_>, general: &str) -> PyResult<bool> {
        let w = self.ws.bind(py).try_borrow()?;
        let t = w.ws.type_of(self.h).map_err(value_error)?;
        Ok(w.ws.type_system().subsumes(w.type_id(general)?, t))
    }

    /// The value at a path, expanding as needed; None if it cannot exist.
    fn get(&self, py: Python<'_>, path: &str) -> PyResult<Option<FeatureStructure>> {
        let r = self.at_path(py, path, |ws, h, p| ws.get(h, p).map_err(value_error))?;
        Ok(r.map(|h| self.with_handle(py, h)))
    }

    /// The value at a path if it is there (without expanding anything).
    fn lookup(&self, py: Python<'_>, path: &str) -> PyResult<Option<FeatureStructure>> {
        let r = self.at_path(py, path, |ws, h, p| ws.lookup(h, p).map_err(value_error))?;
        Ok(r.map(|h| self.with_handle(py, h)))
    }

    /// Unifies with another feature structure.
    fn unify(&self, py: Python<'_>, other: PyRef<'_, FeatureStructure>) -> PyResult<bool> {
        let o = other.handle_in(&self.ws)?;
        let mut w = self.ws.bind(py).try_borrow_mut()?;
        w.ws.unify(self.h, o).map_err(value_error)
    }

    /// Unifies the value at a path with a feature structure or a
    /// description (whose variables are in `vars`, as for `Workspace.fs`).
    #[pyo3(signature = (path, value, vars = None))]
    fn unify_path(
        &self,
        py: Python<'_>,
        path: &str,
        value: Value<'_>,
        vars: Vars<'_>,
    ) -> PyResult<bool> {
        let vars = vars_of(&self.ws, &vars)?;
        match value {
            Value::Fs(v) => {
                let v = v.get().handle_in(&self.ws)?;
                self.at_path(py, path, |ws, h, p| {
                    ws.unify_path(h, p, v).map_err(value_error)
                })
            }
            Value::Desc(d) => self.at_path(py, path, |ws, h, p| {
                unify_path_desc(ws, h, p, d.to_str()?, &vars).map_err(value_error)
            }),
        }
    }

    /// True if unifiable with a feature structure or a description; nothing
    /// changes.
    #[pyo3(signature = (value, vars = None))]
    fn unifiable(&self, py: Python<'_>, value: Value<'_>, vars: Vars<'_>) -> PyResult<bool> {
        let vars = vars_of(&self.ws, &vars)?;
        let mut w = self.ws.bind(py).try_borrow_mut()?;
        match value {
            Value::Fs(v) => {
                w.ws.unifiable(self.h, v.get().handle_in(&self.ws)?)
                    .map_err(value_error)
            }
            Value::Desc(d) => {
                let m = w.ws.mark();
                let r = unify_path_desc(&mut w.ws, self.h, &[], d.to_str()?, &vars);
                w.ws.undo(m).map_err(value_error)?;
                w.ws.release(m).map_err(value_error)?;
                r.map_err(value_error)
            }
        }
    }

    /// Why `unify` fails, as `Workspace.explain_rule` (the roots of the
    /// paths are this feature structure, 0, and the other, 1).
    fn explain_unify(
        &self,
        py: Python<'_>,
        other: PyRef<'_, FeatureStructure>,
    ) -> PyResult<Vec<ClashTuple>> {
        let o = other.handle_in(&self.ws)?;
        let mut w = self.ws.bind(py).try_borrow_mut()?;
        let clashes = w.ws.explain_unify(self.h, o).map_err(value_error)?;
        Ok(w.clash_tuples(clashes))
    }

    /// Replaces the value at a path (ending in a feature) by a feature
    /// structure or a description, for this feature structure only (others
    /// sharing the old value keep it).
    #[pyo3(signature = (path, value, vars = None))]
    fn overwrite(
        &self,
        py: Python<'_>,
        path: &str,
        value: Value<'_>,
        vars: Vars<'_>,
    ) -> PyResult<bool> {
        let vars = vars_of(&self.ws, &vars)?;
        match value {
            Value::Fs(v) => {
                let v = v.get().handle_in(&self.ws)?;
                self.at_path(py, path, |ws, h, p| {
                    ws.overwrite(h, p, v).map_err(value_error)
                })
            }
            Value::Desc(d) => self.at_path(py, path, |ws, h, p| {
                overwrite_desc(ws, h, p, d.to_str()?, &vars).map_err(value_error)
            }),
        }
    }

    /// Replaces the value at a path by a new node of the feature's
    /// appropriate type.
    fn restrict(&self, py: Python<'_>, path: &str) -> PyResult<bool> {
        self.at_path(py, path, |ws, h, p| ws.restrict(h, p).map_err(value_error))
    }

    /// Replaces the value at a path by a new node of a (more general) type
    /// sharing the old value's features.
    fn generalize(&self, py: Python<'_>, path: &str, type_name: &str) -> PyResult<bool> {
        let mut w = self.ws.bind(py).try_borrow_mut()?;
        let p = w.path(path)?;
        let t = w.type_id(type_name)?;
        w.ws.generalize(self.h, &p, t).map_err(value_error)
    }

    /// A copy with the internal sharing kept and sharing with the rest cut.
    fn copy(&self, py: Python<'_>) -> PyResult<FeatureStructure> {
        let h = self
            .ws
            .bind(py)
            .try_borrow_mut()?
            .ws
            .copy(self.h)
            .map_err(value_error)?;
        Ok(self.with_handle(py, h))
    }

    /// Structural equality (including sharing).
    fn equivalent(&self, py: Python<'_>, other: PyRef<'_, FeatureStructure>) -> PyResult<bool> {
        let o = other.handle_in(&self.ws)?;
        let w = self.ws.bind(py).try_borrow()?;
        w.ws.equivalent(self.h, o).map_err(value_error)
    }

    /// The features and their values, as (feature, feature structure) in
    /// the order of the type's features; none for a node not expanded (its
    /// features have their most general values; `get` expands it), a list
    /// or an atom.  Nothing changes.
    fn features(&self, py: Python<'_>) -> PyResult<Vec<(String, FeatureStructure)>> {
        let w = &mut *self.ws.bind(py).try_borrow_mut()?;
        let fs = w.ws.features(self.h).map_err(value_error)?;
        let ts = w.ws.type_system();
        Ok(fs
            .into_iter()
            .map(|(f, n)| (ts.feat_name(f).to_string(), self.with_handle(py, n)))
            .collect())
    }

    /// The elements of a list and its tail (None if the list is closed), or
    /// None if this is not a list.
    #[allow(clippy::type_complexity)]
    fn list_items(
        &self,
        py: Python<'_>,
    ) -> PyResult<Option<(Vec<FeatureStructure>, Option<FeatureStructure>)>> {
        let r = self
            .ws
            .bind(py)
            .try_borrow_mut()?
            .ws
            .list_items(self.h)
            .map_err(value_error)?;
        Ok(r.map(|(elems, tail)| {
            let elems = elems.into_iter().map(|h| self.with_handle(py, h)).collect();
            (elems, tail.map(|h| self.with_handle(py, h)))
        }))
    }

    /// The same node (`==`; see the module).
    fn __eq__(&self, py: Python<'_>, other: &Bound<'_, PyAny>) -> PyResult<bool> {
        let Ok(other) = other.downcast::<FeatureStructure>() else {
            return Ok(false);
        };
        let other = other.get();
        if !self.ws.is(&other.ws) {
            return Ok(false);
        }
        let w = self.ws.bind(py).try_borrow()?;
        w.ws.identical(self.h, other.h).map_err(value_error)
    }

    /// In the description syntax.
    fn __str__(&self, py: Python<'_>) -> PyResult<String> {
        node_to_string(&mut self.ws.bind(py).try_borrow_mut()?.ws, self.h).map_err(value_error)
    }

    fn __repr__(&self, py: Python<'_>) -> String {
        let Ok(w) = self.ws.bind(py).try_borrow() else {
            return format!("<FeatureStructure {} (workspace in use)>", self.h.to_bits());
        };
        match w.ws.type_of(self.h) {
            Ok(t) => format!(
                "<FeatureStructure {}: {}>",
                self.h.to_bits(),
                w.type_name(t)
            ),
            Err(_) => format!("<FeatureStructure {}: invalid>", self.h.to_bits()),
        }
    }
}

/// The context manager of `Workspace.attempt`.
#[pyclass]
pub struct Attempt {
    ws: Py<Workspace>,
    mark: Mark,
    failed: bool,
}

#[pymethods]
impl Attempt {
    fn __enter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// Undo the changes of the block when it ends.
    fn fail(&mut self) {
        self.failed = true;
    }

    /// True if the changes were (or will be) undone.
    #[getter]
    fn failed(&self) -> bool {
        self.failed
    }

    #[pyo3(signature = (exc_type, _exc, _tb))]
    fn __exit__(
        &mut self,
        py: Python<'_>,
        exc_type: Option<Bound<'_, PyAny>>,
        _exc: Option<Bound<'_, PyAny>>,
        _tb: Option<Bound<'_, PyAny>>,
    ) -> PyResult<bool> {
        self.failed |= exc_type.is_some();
        let ws = &mut self.ws.bind(py).try_borrow_mut()?.ws;
        // The block may have undone past the mark: then there is nothing to do.
        if self.failed {
            let _ = ws.undo(self.mark);
        }
        let _ = ws.release(self.mark);
        Ok(false)
    }
}
