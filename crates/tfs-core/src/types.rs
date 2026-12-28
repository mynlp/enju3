//! Type hierarchy and feature appropriateness.
//!
//! A [`TypeSystem`] is built once from a list of [`TypeDecl`]s by
//! [`TypeSystemBuilder::build`] and is immutable afterwards.  Building checks
//! that
//!
//! - every type is defined once and the hierarchy is acyclic,
//! - every pair of types has a unique greatest lower bound (GLB) or none
//!   (a hierarchy that violates this is rejected, not completed),
//! - every feature is introduced by a unique maximal type, and
//! - inherited feature values are compatible.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use rustc_hash::FxHashMap;

/// Identifier of a type.  Built-in types have fixed ids.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct TypeId(pub u32);

impl TypeId {
    pub const BOT: TypeId = TypeId(0);
    pub const LIST: TypeId = TypeId(1);
    pub const STRING: TypeId = TypeId(2);
    pub const INTEGER: TypeId = TypeId(3);
    pub const FLOAT: TypeId = TypeId(4);

    #[inline]
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

const BUILTIN_NAMES: [&str; 5] = ["bot", "list", "string", "integer", "float"];

/// Identifier of a feature.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct FeatId(pub u32);

impl FeatId {
    #[inline]
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Constraint on the value of a feature.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ValueSpec {
    /// A node of (a subtype of) the given type.
    Type(TypeId),
    /// A native list whose elements are of (a subtype of) the given type.
    List(TypeId),
}

impl ValueSpec {
    /// The constraint of type `t`: the type `list` is the list of any
    /// elements (`List(BOT)`), so that a constraint has one form.
    #[inline]
    pub fn of_type(t: TypeId) -> Self {
        if t == TypeId::LIST {
            ValueSpec::List(TypeId::BOT)
        } else {
            ValueSpec::Type(t)
        }
    }
}

/// A type name or a list type in a declaration, before name resolution.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ValueRef {
    Type(String),
    List(String),
}

/// A type declaration: `name <- [parents] + [FEAT\value, ...]`.
#[derive(Clone, Debug)]
pub struct TypeDecl {
    pub name: String,
    pub parents: Vec<String>,
    pub features: Vec<(String, ValueRef)>,
    /// Source line of the declaration (0 if unknown), for error messages.
    pub line: u32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum TypeError {
    BuiltinRedefined {
        name: String,
        line: u32,
    },
    DuplicateType {
        name: String,
        line: u32,
    },
    UndefinedType {
        name: String,
        used_in: String,
        line: u32,
    },
    NoParents {
        name: String,
        line: u32,
    },
    SubtypeOfBuiltin {
        name: String,
        parent: String,
        line: u32,
    },
    Cycle {
        names: Vec<String>,
    },
    NonUniqueGlb {
        a: String,
        b: String,
        candidates: Vec<String>,
    },
    DuplicateFeature {
        name: String,
        feature: String,
        line: u32,
    },
    FeatureMultiplyIntroduced {
        feature: String,
        introducers: Vec<String>,
    },
    IncompatibleValue {
        name: String,
        feature: String,
        values: (String, String),
    },
}

impl fmt::Display for TypeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use TypeError::*;
        match self {
            BuiltinRedefined { name, line } => {
                write!(f, "line {line}: built-in type `{name}` cannot be redefined")
            }
            DuplicateType { name, line } => {
                write!(f, "line {line}: type `{name}` is defined twice")
            }
            UndefinedType {
                name,
                used_in,
                line,
            } => {
                write!(
                    f,
                    "line {line}: undefined type `{name}` used in the definition of `{used_in}`"
                )
            }
            NoParents { name, line } => write!(f, "line {line}: type `{name}` has no parent"),
            SubtypeOfBuiltin { name, parent, line } => {
                write!(
                    f,
                    "line {line}: type `{name}` cannot be a subtype of built-in type `{parent}`"
                )
            }
            Cycle { names } => write!(f, "cyclic type hierarchy among: {}", names.join(", ")),
            NonUniqueGlb { a, b, candidates } => write!(
                f,
                "types `{a}` and `{b}` have no unique greatest lower bound (maximal common subtypes: {})",
                candidates.join(", ")
            ),
            DuplicateFeature {
                name,
                feature,
                line,
            } => {
                write!(
                    f,
                    "line {line}: feature `{feature}` is declared twice in type `{name}`"
                )
            }
            FeatureMultiplyIntroduced {
                feature,
                introducers,
            } => write!(
                f,
                "feature `{feature}` is introduced by more than one maximal type: {}",
                introducers.join(", ")
            ),
            IncompatibleValue {
                name,
                feature,
                values,
            } => write!(
                f,
                "type `{name}`: incompatible values `{}` and `{}` for feature `{feature}`",
                values.0, values.1
            ),
        }
    }
}

impl std::error::Error for TypeError {}

/// Stop collecting GLB errors (and those of incompatible values of features)
/// after this many; one bad declaration can make many pairs ambiguous.
const MAX_GLB_ERRORS: usize = 20;

/// An immutable, checked type hierarchy with feature appropriateness.
#[derive(Debug)]
pub struct TypeSystem {
    names: Vec<String>,
    by_name: FxHashMap<String, TypeId>,
    parents: Vec<Box<[TypeId]>>,
    children: Vec<Box<[TypeId]>>,
    /// Words per row of `desc`.
    words: usize,
    /// Row `t` is the bitset of the subtypes of `t` (including `t`).
    desc: Vec<u64>,
    /// GLBs of incomparable pairs `(min, max)` that have one.  Comparable
    /// pairs are answered from `desc`.
    glb_table: FxHashMap<(u32, u32), TypeId>,
    /// Appropriate features of each type, sorted by feature id.
    features: Vec<Box<[(FeatId, ValueSpec)]>>,
    feat_names: Vec<String>,
    feat_by_name: FxHashMap<String, FeatId>,
    feat_intro: Vec<TypeId>,
}

impl TypeSystem {
    /// Hash of the whole definition (types, hierarchy and features): feature
    /// structures of one type system must only be used with an equal one.
    pub fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        self.names.hash(&mut h);
        self.parents.hash(&mut h);
        self.feat_names.hash(&mut h);
        self.features.hash(&mut h);
        h.finish()
    }

    pub fn num_types(&self) -> usize {
        self.names.len()
    }

    pub fn num_features(&self) -> usize {
        self.feat_names.len()
    }

    pub fn type_id(&self, name: &str) -> Option<TypeId> {
        self.by_name.get(name).copied()
    }

    pub fn type_name(&self, t: TypeId) -> &str {
        &self.names[t.index()]
    }

    pub fn is_builtin(&self, t: TypeId) -> bool {
        t.index() < BUILTIN_NAMES.len()
    }

    pub fn parents(&self, t: TypeId) -> &[TypeId] {
        &self.parents[t.index()]
    }

    /// Direct subtypes of `t`.
    pub fn children(&self, t: TypeId) -> &[TypeId] {
        &self.children[t.index()]
    }

    pub fn type_ids(&self) -> impl Iterator<Item = TypeId> + '_ {
        (0..self.names.len() as u32).map(TypeId)
    }

    /// True if `general` subsumes `specific`, i.e. `specific` is `general`
    /// or one of its subtypes.
    #[inline]
    pub fn subsumes(&self, general: TypeId, specific: TypeId) -> bool {
        let i = specific.index();
        self.desc[general.index() * self.words + i / 64] & (1u64 << (i % 64)) != 0
    }

    /// Greatest lower bound of two types, or `None` if they are incompatible.
    #[inline]
    pub fn glb(&self, a: TypeId, b: TypeId) -> Option<TypeId> {
        if self.subsumes(a, b) {
            Some(b)
        } else if self.subsumes(b, a) {
            Some(a)
        } else {
            let key = if a.0 < b.0 { (a.0, b.0) } else { (b.0, a.0) };
            self.glb_table.get(&key).copied()
        }
    }

    /// GLB of two value constraints.
    pub fn glb_spec(&self, a: ValueSpec, b: ValueSpec) -> Option<ValueSpec> {
        use ValueSpec::*;
        match (a, b) {
            (Type(x), Type(y)) => self.glb(x, y).map(ValueSpec::of_type),
            (List(x), List(y)) => self.glb(x, y).map(List),
            (Type(t), List(e)) | (List(e), Type(t)) => {
                (t == TypeId::BOT || t == TypeId::LIST).then_some(List(e))
            }
        }
    }

    pub fn spec_to_string(&self, v: ValueSpec) -> String {
        match v {
            ValueSpec::Type(t) => self.type_name(t).to_string(),
            ValueSpec::List(TypeId::BOT) => "list".to_string(),
            ValueSpec::List(e) => format!("list({})", self.type_name(e)),
        }
    }

    pub fn feat_id(&self, name: &str) -> Option<FeatId> {
        self.feat_by_name.get(name).copied()
    }

    pub fn feat_name(&self, f: FeatId) -> &str {
        &self.feat_names[f.index()]
    }

    /// The maximal type that introduces `f`.
    pub fn introducer(&self, f: FeatId) -> TypeId {
        self.feat_intro[f.index()]
    }

    /// Features appropriate for `t` with their value constraints, sorted by
    /// feature id.  The position in this slice is the argument slot of the
    /// feature in a node of type `t`.
    pub fn features(&self, t: TypeId) -> &[(FeatId, ValueSpec)] {
        &self.features[t.index()]
    }

    /// The slot in `specific` of each feature of `general`, a supertype
    /// (whose features are some of those of `specific`, in the same order).
    #[inline]
    pub fn slots_in_subtype(
        &self,
        general: TypeId,
        specific: TypeId,
    ) -> impl Iterator<Item = usize> + '_ {
        let sf = self.features(specific);
        let mut j = 0;
        self.features(general).iter().map(move |&(f, _)| {
            while sf[j].0 != f {
                j += 1;
            }
            j += 1;
            j - 1
        })
    }

    /// Argument slot of feature `f` in a node of type `t`.
    #[inline]
    pub fn slot(&self, t: TypeId, f: FeatId) -> Option<usize> {
        self.features[t.index()]
            .binary_search_by_key(&f, |&(g, _)| g)
            .ok()
    }

    pub fn value_spec(&self, t: TypeId, f: FeatId) -> Option<ValueSpec> {
        self.slot(t, f).map(|i| self.features[t.index()][i].1)
    }
}

/// Collects declarations and builds a checked [`TypeSystem`].
#[derive(Default)]
pub struct TypeSystemBuilder {
    decls: Vec<TypeDecl>,
}

impl TypeSystemBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, decl: TypeDecl) -> &mut Self {
        self.decls.push(decl);
        self
    }

    pub fn extend(&mut self, decls: impl IntoIterator<Item = TypeDecl>) -> &mut Self {
        self.decls.extend(decls);
        self
    }

    pub fn build(self) -> Result<TypeSystem, Vec<TypeError>> {
        let mut errors = Vec::new();
        let (names, by_name, decl_of) = self.type_ids(&mut errors);
        let parents = self.parents(&by_name, &decl_of, &mut errors);
        if !errors.is_empty() {
            return Err(errors);
        }
        let n = names.len();
        let (children, topo) = topological_order(&parents, &names)?;
        let words = n.div_ceil(64);
        let desc = descendants(&children, &topo, words);
        let glb_table = glbs(&names, &parents, &desc, &topo, words, &mut errors);
        if !errors.is_empty() {
            return Err(errors);
        }
        let mut ts = TypeSystem {
            names,
            by_name,
            parents: parents.into_iter().map(Vec::into_boxed_slice).collect(),
            children: children.into_iter().map(Vec::into_boxed_slice).collect(),
            words,
            desc,
            glb_table,
            features: Vec::new(),
            feat_names: Vec::new(),
            feat_by_name: FxHashMap::default(),
            feat_intro: Vec::new(),
        };
        let own = self.own_features(&mut ts, &decl_of, &mut errors);
        let introducers = inherit_features(&mut ts, &topo, &own, &mut errors);
        if !errors.is_empty() {
            return Err(errors);
        }
        ts.feat_intro = introducers.iter().map(|v| v[0]).collect();
        Ok(ts)
    }

    /// Type ids: built-ins first, then declarations in order.  The names,
    /// the ids by name, and the declaration of each type.
    #[allow(clippy::type_complexity)]
    fn type_ids(
        &self,
        errors: &mut Vec<TypeError>,
    ) -> (Vec<String>, FxHashMap<String, TypeId>, Vec<Option<usize>>) {
        let mut names: Vec<String> = BUILTIN_NAMES.iter().map(|s| s.to_string()).collect();
        let mut by_name: FxHashMap<String, TypeId> = names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), TypeId(i as u32)))
            .collect();
        let mut decl_of: Vec<Option<usize>> = vec![None; names.len()];
        for (di, d) in self.decls.iter().enumerate() {
            if BUILTIN_NAMES.contains(&d.name.as_str()) {
                errors.push(TypeError::BuiltinRedefined {
                    name: d.name.clone(),
                    line: d.line,
                });
            } else if by_name.contains_key(&d.name) {
                errors.push(TypeError::DuplicateType {
                    name: d.name.clone(),
                    line: d.line,
                });
            } else {
                by_name.insert(d.name.clone(), TypeId(names.len() as u32));
                names.push(d.name.clone());
                decl_of.push(Some(di));
            }
        }
        (names, by_name, decl_of)
    }

    /// The parents of each type (the built-ins' is `bot`).
    fn parents(
        &self,
        by_name: &FxHashMap<String, TypeId>,
        decl_of: &[Option<usize>],
        errors: &mut Vec<TypeError>,
    ) -> Vec<Vec<TypeId>> {
        let n = decl_of.len();
        let mut parents: Vec<Vec<TypeId>> = vec![Vec::new(); n];
        for p in &mut parents[1..BUILTIN_NAMES.len()] {
            p.push(TypeId::BOT);
        }
        for t in BUILTIN_NAMES.len()..n {
            let d = &self.decls[decl_of[t].unwrap()];
            if d.parents.is_empty() {
                errors.push(TypeError::NoParents {
                    name: d.name.clone(),
                    line: d.line,
                });
            }
            for p in &d.parents {
                let Some(pt) = resolve(by_name, p, d, errors) else {
                    continue;
                };
                if pt != TypeId::BOT && pt.index() < BUILTIN_NAMES.len() {
                    errors.push(TypeError::SubtypeOfBuiltin {
                        name: d.name.clone(),
                        parent: p.clone(),
                        line: d.line,
                    });
                } else if !parents[t].contains(&pt) {
                    parents[t].push(pt);
                }
            }
        }
        parents
    }

    /// The features declared by each type, with feature ids in order of
    /// appearance (added to `ts`).
    fn own_features(
        &self,
        ts: &mut TypeSystem,
        decl_of: &[Option<usize>],
        errors: &mut Vec<TypeError>,
    ) -> Vec<Vec<(FeatId, ValueSpec)>> {
        let n = decl_of.len();
        let mut own: Vec<Vec<(FeatId, ValueSpec)>> = vec![Vec::new(); n];
        for t in BUILTIN_NAMES.len()..n {
            let d = &self.decls[decl_of[t].unwrap()];
            for (fname, vref) in &d.features {
                let f = *ts.feat_by_name.entry(fname.clone()).or_insert_with(|| {
                    ts.feat_names.push(fname.clone());
                    FeatId(ts.feat_names.len() as u32 - 1)
                });
                let spec = match vref {
                    ValueRef::Type(v) => resolve(&ts.by_name, v, d, errors).map(ValueSpec::of_type),
                    ValueRef::List(e) => resolve(&ts.by_name, e, d, errors).map(ValueSpec::List),
                };
                if own[t].iter().any(|&(g, _)| g == f) {
                    errors.push(TypeError::DuplicateFeature {
                        name: d.name.clone(),
                        feature: fname.clone(),
                        line: d.line,
                    });
                } else if let Some(spec) = spec {
                    own[t].push((f, spec));
                }
            }
        }
        own
    }
}

/// The children of each type and the types in topological order (parents
/// first); an error if there is a cycle.
#[allow(clippy::type_complexity)]
fn topological_order(
    parents: &[Vec<TypeId>],
    names: &[String],
) -> Result<(Vec<Vec<TypeId>>, Vec<usize>), Vec<TypeError>> {
    let n = parents.len();
    let mut children: Vec<Vec<TypeId>> = vec![Vec::new(); n];
    for (t, ps) in parents.iter().enumerate() {
        for p in ps {
            children[p.index()].push(TypeId(t as u32));
        }
    }
    let mut pending: Vec<usize> = parents.iter().map(Vec::len).collect();
    let mut queue: VecDeque<usize> = (0..n).filter(|&t| pending[t] == 0).collect();
    let mut topo = Vec::with_capacity(n);
    while let Some(t) = queue.pop_front() {
        topo.push(t);
        for c in &children[t] {
            pending[c.index()] -= 1;
            if pending[c.index()] == 0 {
                queue.push_back(c.index());
            }
        }
    }
    if topo.len() < n {
        let names = (0..n)
            .filter(|&t| pending[t] > 0)
            .map(|t| names[t].clone())
            .collect();
        return Err(vec![TypeError::Cycle { names }]);
    }
    Ok((children, topo))
}

/// The bitsets (of `words` words per type) of the descendants of each type,
/// including itself.
fn descendants(children: &[Vec<TypeId>], topo: &[usize], words: usize) -> Vec<u64> {
    let mut desc = vec![0u64; children.len() * words];
    for &t in topo.iter().rev() {
        desc[t * words + t / 64] |= 1 << (t % 64);
        for c in &children[t] {
            let c = c.index();
            for w in 0..words {
                desc[t * words + w] |= desc[c * words + w];
            }
        }
    }
    desc
}

/// The GLBs of the incomparable pairs of types that have common subtypes;
/// an error for each pair whose GLB is not unique (at most
/// `MAX_GLB_ERRORS`), in the order of the pairs.
///
/// A maximal common subtype `c` of incomparable `a` and `b` has two parents
/// or more that are not above another of its parents (if one parent were
/// below all the others, it would be a common subtype above `c`), so only
/// such types (the "joins") are looked at: the pairs of types that have a
/// common join, and the joins below both.  Every common subtype is below a
/// maximal one, which is a join: the GLB is the join below both that
/// subsumes the others, if there is one.  The time is about the number of
/// such pairs times the number of joins / 64, not the cube of the number of
/// types.
fn glbs(
    names: &[String],
    parents: &[Vec<TypeId>],
    desc: &[u64],
    topo: &[usize],
    words: usize,
    errors: &mut Vec<TypeError>,
) -> FxHashMap<(u32, u32), TypeId> {
    let n = names.len();
    let mut glb_table = FxHashMap::default();
    let subsumes = |a: usize, b: usize| desc[a * words + b / 64] & (1 << (b % 64)) != 0;
    // the joins in topological order: the first common join of two types is
    // the one to try as their GLB
    let joins: Vec<usize> = (topo.iter().copied())
        .filter(|&t| {
            let ps = &parents[t];
            let lowest = ps.iter().filter(|p| !ps.iter().any(|q| q != *p && subsumes(p.index(), q.index())));
            lowest.count() > 1
        })
        .collect();
    let k = joins.len();
    if k == 0 {
        return glb_table;
    }
    let kw = k.div_ceil(64);
    // the joins below each type (including itself), from the subtypes up
    let mut index = vec![usize::MAX; n];
    for (j, &t) in joins.iter().enumerate() {
        index[t] = j;
    }
    let mut below = vec![0u64; n * kw];
    for &t in topo.iter().rev() {
        if index[t] != usize::MAX {
            below[t * kw + index[t] / 64] |= 1 << (index[t] % 64);
        }
        for p in &parents[t] {
            let p = p.index();
            for w in 0..kw {
                below[p * kw + w] |= below[t * kw + w];
            }
        }
    }
    // the types above each join (including itself)
    let mut above = vec![0u64; k * words];
    for a in 0..n {
        for j in bits(&below[a * kw..(a + 1) * kw]) {
            above[j * words + a / 64] |= 1 << (a % 64);
        }
    }
    let mut partners = vec![0u64; words];
    let mut inter = vec![0u64; kw];
    let mut glb_errors = 0;
    for a in 0..n {
        let ba = &below[a * kw..(a + 1) * kw];
        // the types with a join below both: those above a join below a
        partners.fill(0);
        for j in bits(ba) {
            for w in 0..words {
                partners[w] |= above[j * words + w];
            }
        }
        for b in bits(&partners).filter(|&b| b > a) {
            if subsumes(a, b) || subsumes(b, a) {
                continue;
            }
            let bb = &below[b * kw..(b + 1) * kw];
            for w in 0..kw {
                inter[w] = ba[w] & bb[w];
            }
            // the common join first in topological order is the GLB iff it
            // subsumes all others
            let cand = bits(&inter).next().unwrap();
            let bc = &below[joins[cand] * kw..(joins[cand] + 1) * kw];
            if (0..kw).all(|w| inter[w] & !bc[w] == 0) {
                glb_table.insert((a as u32, b as u32), TypeId(joins[cand] as u32));
                continue;
            }
            // the maximal common joins, in the order of the types
            let mut maximal: Vec<usize> = bits(&inter)
                .filter(|&j| bits(&inter).all(|i| i == j || !subsumes(joins[i], joins[j])))
                .map(|j| joins[j])
                .collect();
            maximal.sort_unstable();
            errors.push(TypeError::NonUniqueGlb {
                a: names[a].clone(),
                b: names[b].clone(),
                candidates: maximal.into_iter().map(|t| names[t].clone()).collect(),
            });
            glb_errors += 1;
            if glb_errors >= MAX_GLB_ERRORS {
                return glb_table;
            }
        }
    }
    glb_table
}

/// Sets the features of each type, inherited in topological order and
/// unified with its own; the introducers of each feature.
fn inherit_features(
    ts: &mut TypeSystem,
    topo: &[usize],
    own: &[Vec<(FeatId, ValueSpec)>],
    errors: &mut Vec<TypeError>,
) -> Vec<Vec<TypeId>> {
    let n = own.len();
    let mut feats: Vec<BTreeMap<FeatId, ValueSpec>> = vec![BTreeMap::new(); n];
    let mut introducers: Vec<Vec<TypeId>> = vec![Vec::new(); ts.feat_names.len()];
    let mut incompatible = rustc_hash::FxHashSet::default();
    for &t in topo {
        let mut map = BTreeMap::new();
        let sources = ts.parents[t]
            .iter()
            .flat_map(|p| feats[p.index()].iter().map(|(&f, &v)| (f, v, true)))
            .chain(own[t].iter().map(|&(f, v)| (f, v, false)))
            .collect::<Vec<_>>();
        for (f, v, inherited) in sources {
            match map.get(&f).copied() {
                None => {
                    if !inherited {
                        introducers[f.index()].push(TypeId(t as u32));
                    }
                    map.insert(f, v);
                }
                Some(old) => match ts.glb_spec(old, v) {
                    Some(g) => {
                        map.insert(f, g);
                    }
                    // (each feature and pair of values once, at most MAX_GLB_ERRORS)
                    None if incompatible.len() < MAX_GLB_ERRORS && incompatible.insert((f, old, v)) => {
                        errors.push(TypeError::IncompatibleValue {
                            name: ts.names[t].clone(),
                            feature: ts.feat_names[f.index()].clone(),
                            values: (ts.spec_to_string(old), ts.spec_to_string(v)),
                        })
                    }
                    None => {}
                },
            }
        }
        feats[t] = map;
    }
    for (f, intro) in introducers.iter().enumerate() {
        if intro.len() > 1 {
            errors.push(TypeError::FeatureMultiplyIntroduced {
                feature: ts.feat_names[f].clone(),
                introducers: intro.iter().map(|&t| ts.names[t.index()].clone()).collect(),
            });
        }
    }
    ts.features = feats.into_iter().map(|m| m.into_iter().collect()).collect();
    introducers
}

fn resolve(
    by_name: &FxHashMap<String, TypeId>,
    name: &str,
    used_in: &TypeDecl,
    errors: &mut Vec<TypeError>,
) -> Option<TypeId> {
    let t = by_name.get(name).copied();
    if t.is_none() {
        errors.push(TypeError::UndefinedType {
            name: name.to_string(),
            used_in: used_in.name.clone(),
            line: used_in.line,
        });
    }
    t
}

/// Indices of the set bits of a bitset.
fn bits(words: &[u64]) -> impl Iterator<Item = usize> + '_ {
    words.iter().enumerate().flat_map(|(w, &word)| {
        let mut word = word;
        std::iter::from_fn(move || {
            (word != 0).then(|| {
                let b = word.trailing_zeros() as usize;
                word &= word - 1;
                w * 64 + b
            })
        })
    })
}

// The implementation before the joins (quadratic in pairs, cubic in all),
// to check the new one against.
/// The bitsets (of `words` words per type) of the ancestors and of the
/// descendants of each type, including itself.
#[cfg(test)]
fn ancestors_and_descendants_reference(
    parents: &[Vec<TypeId>],
    topo: &[usize],
    words: usize,
) -> (Vec<u64>, Vec<u64>) {
    let n = parents.len();
    let mut anc = vec![0u64; n * words];
    for &t in topo {
        anc[t * words + t / 64] |= 1 << (t % 64);
        for p in &parents[t] {
            let p = p.index();
            for w in 0..words {
                anc[t * words + w] |= anc[p * words + w];
            }
        }
    }
    let mut desc = vec![0u64; n * words];
    for t in 0..n {
        for a in bits(&anc[t * words..(t + 1) * words]) {
            desc[a * words + t / 64] |= 1 << (t % 64);
        }
    }
    (anc, desc)
}

/// The GLBs of the incomparable pairs of types that have common subtypes;
/// an error for each pair whose GLB is not unique (at most
/// `MAX_GLB_ERRORS`).
#[cfg(test)]
fn glbs_reference(
    names: &[String],
    anc: &[u64],
    desc: &[u64],
    rank: &[usize],
    words: usize,
    errors: &mut Vec<TypeError>,
) -> FxHashMap<(u32, u32), TypeId> {
    let n = names.len();
    let mut glb_table = FxHashMap::default();
    let mut inter = vec![0u64; words];
    let mut glb_errors = 0;
    for a in 0..n {
        let da = &desc[a * words..(a + 1) * words];
        for b in a + 1..n {
            let db = &desc[b * words..(b + 1) * words];
            let mut any = false;
            for w in 0..words {
                inter[w] = da[w] & db[w];
                any |= inter[w] != 0;
            }
            // Comparable pairs (the intersection is one of them) need no entry.
            if !any || inter[..] == *da || inter[..] == *db {
                continue;
            }
            // The candidate is the common subtype that comes first in
            // topological order; it is the GLB iff it subsumes all others.
            let cand = bits(&inter).min_by_key(|&t| rank[t]).unwrap();
            let dc = &desc[cand * words..(cand + 1) * words];
            if (0..words).all(|w| inter[w] & !dc[w] == 0) {
                glb_table.insert((a as u32, b as u32), TypeId(cand as u32));
                continue;
            }
            let candidates = bits(&inter)
                .filter(|&t| {
                    (0..words).all(|w| {
                        let own = if w == t / 64 { 1u64 << (t % 64) } else { 0 };
                        anc[t * words + w] & inter[w] & !own == 0
                    })
                })
                .map(|t| names[t].clone())
                .collect();
            errors.push(TypeError::NonUniqueGlb {
                a: names[a].clone(),
                b: names[b].clone(),
                candidates,
            });
            glb_errors += 1;
            if glb_errors >= MAX_GLB_ERRORS {
                return glb_table;
            }
        }
    }
    glb_table
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The GLBs (and the errors) of the joins equal those of the plain
    /// computation over all pairs, on random hierarchies.
    #[test]
    fn glbs_of_joins_as_of_all_pairs() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |m: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % m as u64) as usize
        };
        let (mut with_glbs, mut with_errors) = (0, 0);
        for case in 0..400 {
            let n = 2 + next(if case < 300 { 40 } else { 300 });
            let multi = next(4); // how often a type has several parents
            // types in order: each has parents among the earlier ones (type 0 the root)
            let mut parents: Vec<Vec<TypeId>> = vec![Vec::new()];
            for t in 1..n {
                let mut ps = vec![TypeId(next(t) as u32)];
                while next(4) < multi && ps.len() < t {
                    let p = TypeId(next(t) as u32);
                    if !ps.contains(&p) {
                        ps.push(p);
                    }
                }
                parents.push(ps);
            }
            let names: Vec<String> = (0..n).map(|t| format!("t{t}")).collect();
            let (children, topo) = topological_order(&parents, &names).unwrap();
            let mut rank = vec![0; n];
            for (r, &t) in topo.iter().enumerate() {
                rank[t] = r;
            }
            let words = n.div_ceil(64);
            let desc = descendants(&children, &topo, words);
            let (anc, desc_ref) = ancestors_and_descendants_reference(&parents, &topo, words);
            assert_eq!(desc, desc_ref);
            let (mut e1, mut e2) = (Vec::new(), Vec::new());
            let t1 = glbs(&names, &parents, &desc, &topo, words, &mut e1);
            let t2 = glbs_reference(&names, &anc, &desc, &rank, words, &mut e2);
            assert_eq!(t1, t2, "case {case}");
            assert_eq!(format!("{e1:?}"), format!("{e2:?}"), "case {case}");
            (with_glbs, with_errors) = (with_glbs + !t1.is_empty() as usize, with_errors + !e1.is_empty() as usize);
        }
        // both kinds of hierarchies were made
        assert!(with_glbs > 100 && with_errors > 100, "{with_glbs} {with_errors}");
    }

    fn decl(name: &str, parents: &[&str], features: &[(&str, &str)]) -> TypeDecl {
        TypeDecl {
            name: name.into(),
            parents: parents.iter().map(|s| s.to_string()).collect(),
            features: features
                .iter()
                .map(|&(f, v)| {
                    let v = match v.strip_prefix("list:") {
                        Some(e) => ValueRef::List(e.into()),
                        None => ValueRef::Type(v.into()),
                    };
                    (f.to_string(), v)
                })
                .collect(),
            line: 0,
        }
    }

    fn build(decls: Vec<TypeDecl>) -> Result<TypeSystem, Vec<TypeError>> {
        let mut b = TypeSystemBuilder::new();
        b.extend(decls);
        b.build()
    }

    /// head > {verbal, nominal} > gerund; verbal > verb.
    fn sample() -> TypeSystem {
        build(vec![
            decl("head", &["bot"], &[("AGR", "agr")]),
            decl("verbal", &["head"], &[("VFORM", "vform")]),
            decl("nominal", &["head"], &[("CASE", "case")]),
            decl("verb", &["verbal"], &[]),
            decl("gerund", &["verbal", "nominal"], &[]),
            decl("agr", &["bot"], &[]),
            decl("vform", &["bot"], &[]),
            decl("fin", &["vform"], &[]),
            decl("case", &["bot"], &[]),
            decl("val", &["bot"], &[("SUBJ", "list:head"), ("PHON", "list")]),
        ])
        .unwrap()
    }

    #[test]
    fn glb_and_subsumption() {
        let ts = sample();
        let t = |n| ts.type_id(n).unwrap();
        assert!(ts.subsumes(TypeId::BOT, t("verb")));
        assert!(ts.subsumes(t("head"), t("gerund")));
        assert!(!ts.subsumes(t("verb"), t("head")));
        assert_eq!(ts.glb(t("verbal"), t("nominal")), Some(t("gerund")));
        assert_eq!(ts.glb(t("head"), t("verb")), Some(t("verb")));
        assert_eq!(ts.glb(t("verb"), t("nominal")), None);
        assert_eq!(ts.glb(t("agr"), t("case")), None);
        assert_eq!(ts.glb(TypeId::BOT, TypeId::STRING), Some(TypeId::STRING));
        assert_eq!(ts.children(t("verbal")), &[t("verb"), t("gerund")]);
    }

    #[test]
    fn features_are_inherited() {
        let ts = sample();
        let t = |n| ts.type_id(n).unwrap();
        let f = |n| ts.feat_id(n).unwrap();
        let names: Vec<_> = ts
            .features(t("gerund"))
            .iter()
            .map(|&(g, _)| ts.feat_name(g))
            .collect();
        assert_eq!(names, ["AGR", "VFORM", "CASE"]);
        assert_eq!(ts.introducer(f("VFORM")), t("verbal"));
        assert_eq!(ts.slot(t("gerund"), f("CASE")), Some(2));
        assert_eq!(ts.slot(t("verb"), f("CASE")), None);
        assert_eq!(
            ts.value_spec(t("val"), f("SUBJ")),
            Some(ValueSpec::List(t("head")))
        );
        assert_eq!(
            ts.value_spec(t("val"), f("PHON")),
            Some(ValueSpec::List(TypeId::BOT))
        );
    }

    #[test]
    fn redeclared_feature_value_is_narrowed() {
        let ts = build(vec![
            decl("a", &["bot"], &[("F", "vform")]),
            decl("b", &["a"], &[("F", "fin")]),
            decl("vform", &["bot"], &[]),
            decl("fin", &["vform"], &[]),
        ])
        .unwrap();
        let (b, fin, f) = (
            ts.type_id("b").unwrap(),
            ts.type_id("fin").unwrap(),
            ts.feat_id("F").unwrap(),
        );
        assert_eq!(ts.value_spec(b, f), Some(ValueSpec::Type(fin)));
    }

    #[test]
    fn non_unique_glb_is_rejected() {
        // c and d are both maximal common subtypes of a and b.
        let errs = build(vec![
            decl("a", &["bot"], &[]),
            decl("b", &["bot"], &[]),
            decl("c", &["a", "b"], &[]),
            decl("d", &["a", "b"], &[]),
        ])
        .unwrap_err();
        assert_eq!(
            errs,
            vec![TypeError::NonUniqueGlb {
                a: "a".into(),
                b: "b".into(),
                candidates: vec!["c".into(), "d".into()]
            }]
        );
    }

    #[test]
    fn hierarchy_errors() {
        let errs = build(vec![decl("a", &["b"], &[]), decl("b", &["a"], &[])]).unwrap_err();
        assert!(matches!(&errs[..], [TypeError::Cycle { .. }]));

        let errs = build(vec![decl("a", &["nope"], &[]), decl("a", &["bot"], &[])]).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| matches!(e, TypeError::DuplicateType { .. }))
        );
        assert!(
            errs.iter()
                .any(|e| matches!(e, TypeError::UndefinedType { .. }))
        );

        let errs = build(vec![
            decl("s", &["string"], &[]),
            decl("list", &["bot"], &[]),
        ])
        .unwrap_err();
        assert!(
            errs.iter()
                .any(|e| matches!(e, TypeError::SubtypeOfBuiltin { .. }))
        );
        assert!(
            errs.iter()
                .any(|e| matches!(e, TypeError::BuiltinRedefined { .. }))
        );
    }

    #[test]
    fn feature_errors() {
        let errs = build(vec![
            decl("a", &["bot"], &[("F", "bot")]),
            decl("b", &["bot"], &[("F", "bot")]),
        ])
        .unwrap_err();
        assert!(matches!(
            &errs[..],
            [TypeError::FeatureMultiplyIntroduced { .. }]
        ));

        let errs = build(vec![
            decl("a", &["bot"], &[("F", "x")]),
            decl("b", &["a"], &[("F", "y")]),
            decl("x", &["bot"], &[]),
            decl("y", &["bot"], &[]),
        ])
        .unwrap_err();
        assert!(matches!(&errs[..], [TypeError::IncompatibleValue { .. }]));

        let errs = build(vec![decl("a", &["bot"], &[("F", "bot"), ("F", "bot")])]).unwrap_err();
        assert!(matches!(&errs[..], [TypeError::DuplicateFeature { .. }]));
    }
}
