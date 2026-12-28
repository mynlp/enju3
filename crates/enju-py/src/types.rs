//! Python class `TypeSystem`: a type hierarchy with the appropriate features
//! of each type (see [`tfs_core::TypeSystem`]), from a type file (the format
//! of types.tfs) or of a grammar (`Grammar.type_system`).
//!
//! ```python
//! ts = enju_parser.TypeSystem("grammars/english/types.tfs")
//! ts.is_subtype("hpsg_verb", "hpsg_head")
//! ts.features("hpsg_synsem")     # [("LOCAL", "hpsg_local"), ...]
//! ws = enju_parser.Workspace(ts)  # feature structures over it
//! ```
//!
//! Types are given by name; an unknown name raises `ValueError`.

use std::sync::Arc;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use tfs_core::{TypeId, TypeSystem as Ts};
use tfs_text::load_type_system;

/// A type system.
#[pyclass(frozen)]
pub struct TypeSystem {
    pub(crate) ts: Arc<Ts>,
}

impl TypeSystem {
    fn id(&self, name: &str) -> PyResult<TypeId> {
        self.ts
            .type_id(name)
            .ok_or_else(|| PyValueError::new_err(format!("unknown type `{name}`")))
    }

    fn names(&self, ids: impl IntoIterator<Item = TypeId>) -> Vec<String> {
        ids.into_iter()
            .map(|t| self.ts.type_name(t).to_string())
            .collect()
    }
}

#[pymethods]
impl TypeSystem {
    /// The type system of a type file.
    #[new]
    fn new(path: &str) -> PyResult<Self> {
        let src = std::fs::read_to_string(path)
            .map_err(|e| PyValueError::new_err(format!("{path}: {e}")))?;
        let ts =
            load_type_system(&src).map_err(|e| PyValueError::new_err(format!("{path}: {e}")))?;
        Ok(TypeSystem { ts: Arc::new(ts) })
    }

    /// The names of all types (the built-in ones too), in the order of
    /// their ids.
    fn types(&self) -> Vec<String> {
        self.names(self.ts.type_ids())
    }

    /// True if the type exists.
    fn __contains__(&self, name: &str) -> bool {
        self.ts.type_id(name).is_some()
    }

    /// True if `t` is `general` or one of its subtypes.
    fn is_subtype(&self, t: &str, general: &str) -> PyResult<bool> {
        Ok(self.ts.subsumes(self.id(general)?, self.id(t)?))
    }

    /// The immediate supertypes of a type.
    fn parents(&self, t: &str) -> PyResult<Vec<String>> {
        Ok(self.names(self.ts.parents(self.id(t)?).iter().copied()))
    }

    /// The immediate subtypes of a type.
    fn children(&self, t: &str) -> PyResult<Vec<String>> {
        Ok(self.names(self.ts.children(self.id(t)?).iter().copied()))
    }

    /// All subtypes of a type (itself first).
    fn subtypes(&self, t: &str) -> PyResult<Vec<String>> {
        let t = self.id(t)?;
        Ok(self.names(
            self.ts.type_ids().filter(|&u| u == t).chain(
                self.ts
                    .type_ids()
                    .filter(|&u| u != t && self.ts.subsumes(t, u)),
            ),
        ))
    }

    /// The greatest lower bound (unification) of two types; None if they do
    /// not unify.
    fn glb(&self, a: &str, b: &str) -> PyResult<Option<String>> {
        Ok(self
            .ts
            .glb(self.id(a)?, self.id(b)?)
            .map(|t| self.ts.type_name(t).to_string()))
    }

    /// The appropriate features of a type and the most general value of
    /// each (a type, or `list(T)` for a list of T), in the order of the
    /// type's feature structures.
    fn features(&self, t: &str) -> PyResult<Vec<(String, String)>> {
        let t = self.id(t)?;
        Ok(self
            .ts
            .features(t)
            .iter()
            .map(|&(f, v)| (self.ts.feat_name(f).to_string(), self.ts.spec_to_string(v)))
            .collect())
    }

    /// The type that introduces a feature (its most general appropriate
    /// type).
    fn introducer(&self, feature: &str) -> PyResult<String> {
        let f = self
            .ts
            .feat_id(feature)
            .ok_or_else(|| PyValueError::new_err(format!("unknown feature `{feature}`")))?;
        Ok(self.ts.type_name(self.ts.introducer(f)).to_string())
    }

    fn __len__(&self) -> usize {
        self.ts.num_types()
    }
}
