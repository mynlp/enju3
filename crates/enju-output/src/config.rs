//! `[output]` of `grammar.toml` and its compiled form.

use rustc_hash::FxHashMap;
use serde::Deserialize;
use tfs_core::{FsPtr, Step, Store, TypeId, Unifier};
use tfs_text::parse_path;

use crate::pas::{PasConfig, PasSpec};

// ---------------------------------------------------------------------------
// Configuration

/// `[output]` of `grammar.toml`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputConfig {
    /// Suffix removed from rule names to make schema labels.
    #[serde(default)]
    schema_suffix: String,
    /// Path from a mother to its head daughter.
    head_daughter: String,
    /// Path from a sign to the position of its semantic head word.
    head_position: String,
    /// Rules whose phrases get the extra category `COOD`.
    #[serde(default)]
    coordination: Vec<String>,
    /// Path from a sign to its head, and the symbols of head types (exact).
    head: String,
    head_symbols: Vec<(String, String)>,
    phrase_cat: Vec<LabelConfig>,
    #[serde(default)]
    xcat: Vec<LabelConfig>,
    verb: Option<VerbConfig>,
    #[serde(default)]
    word: Vec<WordAttrConfig>,
    /// Base POS tags of inflected forms in the predicate-argument relations;
    /// others are their own.
    #[serde(default)]
    base_pos: Vec<(String, String)>,
    /// The predicate-argument structures.
    pas: PasConfig,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CondConfig {
    unifies: Option<String>,
    not_unifies: Option<String>,
    path: Option<String>,
    is: Option<String>,
    under: Option<String>,
    relation_under: Option<String>,
    relation_not_under: Option<String>,
    #[serde(default)]
    relation_is_not: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LabelConfig {
    label: String,
    #[serde(default)]
    heads: Vec<String>,
    #[serde(default)]
    when: Vec<CondConfig>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct VerbConfig {
    relation_under: String,
    #[serde(default)]
    pass: Vec<(String, String)>,
    #[serde(rename = "type")]
    type_path: String,
    rules: Vec<VerbRuleConfig>,
    tense_default: String,
    aspect_default: String,
    aspect_order: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct VerbRuleConfig {
    feature: String,
    value: String,
    #[serde(default)]
    when: Vec<CondConfig>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WordAttrConfig {
    name: String,
    rules: Vec<ValueConfig>,
    path: Option<String>,
    #[serde(default)]
    table: Vec<(String, String)>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ValueConfig {
    value: String,
    #[serde(default)]
    when: Vec<CondConfig>,
}

// ---------------------------------------------------------------------------
// Compiled configuration

pub(super) enum TypeTest {
    Is(TypeId),
    Under(TypeId),
}

#[derive(Default)]
pub(super) struct Cond {
    pub(super) unifies: Option<FsPtr>,
    pub(super) not_unifies: Option<FsPtr>,
    pub(super) path: Option<(Vec<Step>, TypeTest)>,
    pub(super) relation_under: Option<TypeId>,
    pub(super) relation_not_under: Option<TypeId>,
    pub(super) relation_is_not: Vec<TypeId>,
}

pub(super) struct Label {
    pub(super) label: String,
    pub(super) heads: Vec<String>,
    pub(super) when: Vec<Cond>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum VerbFeature {
    Tense,
    Aspect,
}

pub(super) struct VerbRule {
    pub(super) feature: VerbFeature,
    pub(super) value: String,
    pub(super) when: Vec<Cond>,
}

pub(super) struct Verb {
    pub(super) relation_under: TypeId,
    pub(super) pass: Vec<(TypeId, tfs_core::FeatId)>,
    pub(super) type_path: Vec<Step>,
    pub(super) rules: Vec<VerbRule>,
    pub(super) tense_default: String,
    pub(super) aspect_default: String,
    pub(super) aspect_order: Vec<String>,
}

pub(super) struct WordAttr {
    pub(super) name: String,
    pub(super) rules: Vec<(String, Vec<Cond>)>,
    pub(super) path: Vec<Step>,
    pub(super) table: FxHashMap<TypeId, String>,
}

/// [`OutputConfig`] with descriptions, paths and types resolved.
pub(crate) struct Output {
    pub(super) schema_suffix: String,
    pub(super) head_daughter: Vec<Step>,
    pub(super) head_position: Vec<Step>,
    pub(super) coordination: Vec<String>,
    pub(super) head: Vec<Step>,
    pub(super) head_symbols: FxHashMap<TypeId, String>,
    pub(super) phrase_cat: Vec<Label>,
    pub(super) xcat: Vec<Label>,
    pub(super) verb: Option<Verb>,
    pub(super) word: Vec<WordAttr>,
    pub(super) base_pos: FxHashMap<String, String>,
    pub(super) pas: PasSpec,
}

impl Output {
    pub(crate) fn compile(
        cf: &OutputConfig,
        store: &mut Store,
        u: &mut Unifier,
    ) -> Result<Output, String> {
        let ts = store.type_system().clone();
        let path = |p: &str| parse_path(&ts, p).map_err(|e| e.to_string());
        let ty = |t: &str| ts.type_id(t).ok_or_else(|| format!("unknown type `{t}`"));
        let table = |t: &[(String, String)]| -> Result<FxHashMap<TypeId, String>, String> {
            t.iter().map(|(k, v)| Ok((ty(k)?, v.clone()))).collect()
        };
        let mut desc = |d: &Option<String>, store: &mut Store| -> Result<Option<FsPtr>, String> {
            d.as_ref()
                .map(|d| tfs_text::parse_fs(store, u, d).map_err(|e| format!("{d}: {e}")))
                .transpose()
        };
        let mut conds = |cs: &[CondConfig], store: &mut Store| -> Result<Vec<Cond>, String> {
            cs.iter()
                .map(|c| {
                    let test = match (&c.is, &c.under) {
                        (Some(t), None) => Some(TypeTest::Is(ty(t)?)),
                        (None, Some(t)) => Some(TypeTest::Under(ty(t)?)),
                        (None, None) => None,
                        _ => return Err("both `is` and `under` in a condition".into()),
                    };
                    let path = match (&c.path, test) {
                        (Some(p), Some(t)) => Some((path(p)?, t)),
                        (None, None) => None,
                        _ => return Err("`path` needs `is` or `under`".into()),
                    };
                    Ok(Cond {
                        unifies: desc(&c.unifies, store)?,
                        not_unifies: desc(&c.not_unifies, store)?,
                        path,
                        relation_under: c.relation_under.as_deref().map(ty).transpose()?,
                        relation_not_under: c.relation_not_under.as_deref().map(ty).transpose()?,
                        relation_is_not: c
                            .relation_is_not
                            .iter()
                            .map(|t| ty(t))
                            .collect::<Result<_, _>>()?,
                    })
                })
                .collect()
        };
        let mut labels = |ls: &[LabelConfig], store: &mut Store| -> Result<Vec<Label>, String> {
            ls.iter()
                .map(|l| {
                    Ok(Label {
                        label: l.label.clone(),
                        heads: l.heads.clone(),
                        when: conds(&l.when, store)?,
                    })
                })
                .collect()
        };
        let phrase_cat = labels(&cf.phrase_cat, store)?;
        let xcat = labels(&cf.xcat, store)?;
        let verb = match &cf.verb {
            None => None,
            Some(v) => Some(Verb {
                relation_under: ty(&v.relation_under)?,
                pass: v
                    .pass
                    .iter()
                    .map(|(r, f)| {
                        Ok((
                            ty(r)?,
                            ts.feat_id(f)
                                .ok_or_else(|| format!("unknown feature `{f}`"))?,
                        ))
                    })
                    .collect::<Result<_, String>>()?,
                type_path: path(&v.type_path)?,
                rules: v
                    .rules
                    .iter()
                    .map(|r| {
                        let feature = match r.feature.as_str() {
                            "tense" => VerbFeature::Tense,
                            "aspect" => VerbFeature::Aspect,
                            f => return Err(format!("unknown verb feature `{f}`")),
                        };
                        Ok(VerbRule {
                            feature,
                            value: r.value.clone(),
                            when: conds(&r.when, store)?,
                        })
                    })
                    .collect::<Result<_, String>>()?,
                tense_default: v.tense_default.clone(),
                aspect_default: v.aspect_default.clone(),
                aspect_order: v.aspect_order.clone(),
            }),
        };
        let word = cf
            .word
            .iter()
            .map(|w| {
                Ok(WordAttr {
                    name: w.name.clone(),
                    rules: w
                        .rules
                        .iter()
                        .map(|r| Ok((r.value.clone(), conds(&r.when, store)?)))
                        .collect::<Result<_, String>>()?,
                    path: w.path.as_deref().map(path).transpose()?.unwrap_or_default(),
                    table: table(&w.table)?,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(Output {
            schema_suffix: cf.schema_suffix.clone(),
            head_daughter: path(&cf.head_daughter)?,
            head_position: path(&cf.head_position)?,
            coordination: cf.coordination.clone(),
            head: path(&cf.head)?,
            head_symbols: table(&cf.head_symbols)?,
            phrase_cat,
            xcat,
            verb,
            word,
            base_pos: cf.base_pos.iter().cloned().collect(),
            pas: PasSpec::compile(&ts, &cf.pas).map_err(|e| format!("pas: {e}"))?,
        })
    }
}
