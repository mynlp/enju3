//! A grammar package: everything the parser needs for one grammar, loaded
//! from a `grammar.toml`.

use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hpsg_grammar::{Grammar, GrammarError, Phase, RuleSet};
use rustc_hash::FxHashMap;
use serde::Deserialize;
use tfs_core::{
    FsDb, FsPtr, Lookup, QcValue, QuickCheck, Restrictor, Step, Store, TypeSystem, Unifier, fs,
};
use tfs_text::{DbError, load_fs_db, load_type_system, parse_path};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParseConfig {
    /// Features removed while parsing.
    #[serde(default)]
    pub restrict: Vec<String>,
    #[serde(default)]
    pub quick_check: Vec<String>,
}

/// Building semantics along a parse tree (`[semantics]` of `grammar.toml`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticsConfig {
    /// Description unified with a lexical entry's template, with `{surface}`,
    /// `{template}` (as strings), `{position}` (the word's index) and
    /// `{NAME}` for any other property NAME of the word (as a string, e.g.
    /// `{lemma}`; see [`Word`]) substituted.
    /// A word without a property that the description names is an error.
    pub lexical: String,
    /// Paths from a mother to its daughters: each daughter of each rule is
    /// in the mother at one of them (with the full signs).
    pub daughters: Vec<String>,
}

/// Layout of `grammar.toml`.
#[derive(Deserialize)]
struct ConfigFile {
    types: PathBuf,
    /// Without it, the grammar has no templates (unless given to
    /// [`Package::load_with_templates`]).
    #[serde(default)]
    templates: Option<PathBuf>,
    rules: PathBuf,
    parse: ParseConfig,
    semantics: Option<SemanticsConfig>,
    /// The other tables, for other programs (e.g. the output of a grammar).
    #[serde(flatten)]
    other: toml::Table,
}

#[derive(Debug)]
pub struct LoadError {
    pub path: PathBuf,
    pub message: String,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.message)
    }
}

impl std::error::Error for LoadError {}

/// An input word: its surface form and other properties by name (e.g.
/// `lemma`), for `[semantics] lexical` (see [`SemanticsConfig::lexical`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Word {
    pub surface: String,
    /// (name, value), in no particular order; a name at most once.
    pub fields: Vec<(String, String)>,
}

impl Word {
    /// A word without other properties.
    pub fn new(surface: impl Into<String>) -> Word {
        Word {
            surface: surface.into(),
            fields: Vec::new(),
        }
    }

    /// The word with the property `name` set to `value` (replaced if it
    /// was set).
    pub fn with(mut self, name: impl Into<String>, value: impl Into<String>) -> Word {
        let (name, value) = (name.into(), value.into());
        match self.fields.iter_mut().find(|(n, _)| *n == name) {
            Some(f) => f.1 = value,
            None => self.fields.push((name, value)),
        }
        self
    }

    /// The value of the property `name`, if set.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// A loaded grammar.  Immutable; share it between parsers
/// (one per thread) with an `Arc`.
pub struct Package {
    pub ts: Arc<TypeSystem>,
    /// Templates, their parse-phase copies and the compiled rules.
    pub store: Store,
    pub grammar: Grammar,
    pub template_names: Vec<String>,
    /// The cells of the parse-phase (restricted) templates in the store,
    /// indexed like `template_names`.
    pub(crate) template_cells: Vec<Range<u32>>,
    /// The templates themselves (for building semantics).
    pub(crate) full_templates: Vec<FsPtr>,
    template_index: FxHashMap<String, u32>,
    pub(crate) qc: QuickCheck,
    /// Quick check vectors of the daughters of each rule (parse phase).
    pub(crate) rule_qc: Vec<Vec<Vec<QcValue>>>,
    pub parse: ParseConfig,
    /// The features of `parse.restrict`.
    restrictor: Restrictor,
    pub(crate) semantics: Option<SemanticsSpec>,
    /// The tables of `grammar.toml` that are not the parser's, for other
    /// programs: they may add descriptions to [`Package::store`] before the
    /// package is shared, so that every parser's store has them.
    pub tables: toml::Table,
}

/// [`SemanticsConfig`] with paths resolved.
pub(crate) struct SemanticsSpec {
    pub lexical: String,
    /// For each rule, the path from the mother to each daughter (full phase).
    pub daughter_paths: Vec<Vec<Vec<Step>>>,
}

impl Package {
    /// Loads the package described by a `grammar.toml`.
    pub fn load(config: &Path) -> Result<Package, LoadError> {
        Self::load_with_templates(config, None)
    }

    /// Loads the package described by a `grammar.toml`, with the lexical
    /// templates of `templates` (a file of `"name" := FS.` lines) instead of
    /// those named in it, if given.
    pub fn load_with_templates(
        config: &Path,
        templates: Option<&Path>,
    ) -> Result<Package, LoadError> {
        let err = |path: &Path, message: String| LoadError {
            path: path.to_path_buf(),
            message,
        };
        let text = std::fs::read_to_string(config).map_err(|e| err(config, e.to_string()))?;
        let cf: ConfigFile = toml::from_str(&text).map_err(|e| err(config, e.to_string()))?;
        let dir = config.parent().unwrap_or(Path::new("."));

        let types_path = dir.join(&cf.types);
        let src =
            std::fs::read_to_string(&types_path).map_err(|e| err(&types_path, e.to_string()))?;
        let ts = Arc::new(load_type_system(&src).map_err(|e| err(&types_path, e.to_string()))?);

        let templates_path = templates
            .map(Path::to_path_buf)
            .or_else(|| cf.templates.as_ref().map(|t| dir.join(t)));
        let (mut store, db) = match &templates_path {
            // (the error without its path, which `err` adds)
            Some(path) => load_fs_db(ts.clone(), path).map_err(|e| match e {
                DbError::Io(_, e) => err(path, e.to_string()),
                DbError::Syntax(_, e) => err(path, e.to_string()),
            })?,
            None => (Store::new(ts.clone()), FsDb::new()),
        };

        let feats = cf
            .parse
            .restrict
            .iter()
            .map(|f| {
                ts.feat_id(f)
                    .ok_or_else(|| err(config, format!("unknown feature `{f}` in parse.restrict")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let restrictor = Restrictor::new(&ts, &feats);
        let mut u = Unifier::new();

        let rules_path = dir.join(&cf.rules);
        let src =
            std::fs::read_to_string(&rules_path).map_err(|e| err(&rules_path, e.to_string()))?;
        let grammar = Grammar::load(&mut store, &mut u, &src, &restrictor)
            .map_err(|e| err(&rules_path, e.to_string()))?;

        let mut template_names = Vec::new();
        let mut template_cells = Vec::new();
        let mut full_templates = Vec::new();
        let mut index = FxHashMap::default();
        for (name, fs) in db.iter() {
            index.insert(name.to_string(), template_names.len() as u32);
            template_names.push(name.to_string());
            let t = fs::copy_restricted(&mut u, &mut store, fs, &restrictor);
            template_cells.push(t.0..store.len() as u32);
            full_templates.push(fs);
        }

        let paths = cf
            .parse
            .quick_check
            .iter()
            .map(|p| parse_path(&ts, p).map_err(|e| err(config, e.to_string())))
            .collect::<Result<Vec<_>, _>>()?;
        let qc = QuickCheck::new(paths);
        let rule_qc = grammar
            .rules()
            .iter()
            .map(|r| {
                r.daughters(Phase::Parse)
                    .iter()
                    .map(|&d| qc.vector(&store, d))
                    .collect()
            })
            .collect();

        let semantics =
            cf.semantics
                .map(|sc| -> Result<SemanticsSpec, LoadError> {
                    let paths = (sc.daughters.iter())
                        .map(|p| parse_path(&ts, p).map_err(|e| err(config, e.to_string())))
                        .collect::<Result<Vec<_>, _>>()?;
                    let daughter_paths = grammar
                        .rules()
                        .iter()
                        .map(|r| {
                            r.daughters(Phase::Full)
                                .iter()
                                .enumerate()
                                .map(|(i, &d)| {
                                    daughter_path(&store, r.mother(Phase::Full), d, &paths)
                                        .ok_or_else(|| {
                                            err(
                                                config,
                                                format!(
                                                    "{}: daughter {} is at none of the paths of \
                                                 semantics.daughters",
                                                    r.name,
                                                    i + 1
                                                ),
                                            )
                                        })
                                })
                                .collect()
                        })
                        .collect::<Result<_, _>>()?;
                    Ok(SemanticsSpec {
                        lexical: sc.lexical,
                        daughter_paths,
                    })
                })
                .transpose()?;

        for (key, value) in &cf.other {
            if !value.is_table() {
                return Err(err(config, format!("unknown key `{key}`")));
            }
        }

        Ok(Package {
            ts,
            store,
            grammar,
            template_names,
            template_cells,
            full_templates,
            template_index: index,
            qc,
            rule_qc,
            restrictor,
            parse: cf.parse,
            semantics,
            tables: cf.other,
        })
    }

    /// Loads a separate rule file over the grammar's types (e.g. enju3-devel's
    /// inverse schemas), which may refer to the grammar's macros.  Its rules
    /// are for [`Grammar::ws_apply_rule`] on a workspace.
    pub fn load_rules(&self, src: &str) -> Result<RuleSet, GrammarError> {
        RuleSet::load(self.ts.clone(), src, &self.restrictor, Some(&self.grammar))
    }

    /// The id of a template, for lexical entries given by name (e.g. by a supertagger).
    pub fn template_id(&self, name: &str) -> Option<u32> {
        self.template_index.get(name).copied()
    }

    /// A lexical template (in `store`, not restricted).
    pub fn template(&self, id: u32) -> FsPtr {
        self.full_templates[id as usize]
    }

    /// A lexical template as the parser uses it (restricted, see
    /// [`ParseConfig::restrict`]).
    pub fn parse_template(&self, id: u32) -> FsPtr {
        FsPtr(self.template_cells[id as usize].start)
    }

    /// The paths from the mother of rule `rule` to its daughters (with the
    /// full signs; None without `[semantics]`).
    pub fn daughter_paths(&self, rule: usize) -> Option<&[Vec<Step>]> {
        Some(&self.semantics.as_ref()?.daughter_paths[rule])
    }

    /// The quick check of the parser (the paths of [`ParseConfig::quick_check`]).
    pub fn quick_check(&self) -> &QuickCheck {
        &self.qc
    }
}

/// The first of `paths` at which `from` has the node `to` (by identity).
fn daughter_path(store: &Store, from: FsPtr, to: FsPtr, paths: &[Vec<Step>]) -> Option<Vec<Step>> {
    let target = store.id(to);
    paths
        .iter()
        .find(|p| match store.follow_path(from, p) {
            Lookup::Node(n) => store.id(n) == target,
            _ => false,
        })
        .cloned()
}
