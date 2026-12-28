//! Predicate-argument structures, read from the words' relations in the full
//! signs of a parse (`[output.pas]` of `grammar.toml`).
//!
//! A word's sign has relations (at the paths `relations`); the word's own
//! relation is the one whose predicate (`predicate`) is the word's lexical
//! specification (`lex_spec`, by identity).  The type of the relation, less
//! `relation_suffix`, is the predicate's label, and the values of its argument
//! features (`arguments`) are the relations of the argument words, whose
//! positions are at `argument_position`.

use serde::Deserialize;
use tfs_core::{FeatId, FsPtr, Lookup, Node, Step, Store, TypeId, TypeSystem};
use tfs_text::parse_path;

use hpsg_parser::{Semantics, node};

/// `[output.pas]` of `grammar.toml`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasConfig {
    /// Path from a word's sign to its lexical specification, which the
    /// predicate of the word's own relation is identical to.
    lex_spec: String,
    /// Paths from a word's sign to its relations (a relation or a list).
    relations: Vec<String>,
    /// Path from a relation to its predicate.
    predicate: String,
    /// Argument features of relations and their labels.
    arguments: Vec<(String, String)>,
    /// Path from an argument relation to the argument word's position.
    argument_position: String,
    /// Path from a sign to its semantic head relation (the root of the
    /// predicate-argument relations of a sentence).
    head: Option<String>,
    /// Relation type of unknown arguments (besides non-maximal types).
    unknown: String,
    /// Suffix removed from relation type names to make predicate labels.
    #[serde(default)]
    relation_suffix: String,
}

/// [`PasConfig`] with paths, features and types resolved.
pub(crate) struct PasSpec {
    lex_spec: Vec<Step>,
    relations: Vec<Vec<Step>>,
    predicate: Vec<Step>,
    arguments: Vec<(FeatId, String)>,
    pub(crate) argument_position: Vec<Step>,
    head: Option<Vec<Step>>,
    unknown: TypeId,
    relation_suffix: String,
}

/// An argument: a word of the sentence, or unknown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arg {
    Word(usize),
    Unknown,
}

/// The predicate of a word and its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pas {
    pub pred: String,
    pub args: Vec<(String, Arg)>,
}

impl Pas {
    /// The line of a word in a file of predicate-argument structures (as
    /// read by tools/eval): `pred(<TAB>label=arg)*`, an argument being a
    /// word index or `unk`.
    pub fn to_line(&self) -> String {
        let mut s = self.pred.clone();
        for (label, arg) in &self.args {
            match arg {
                Arg::Word(i) => s += &format!("\t{label}={i}"),
                Arg::Unknown => s += &format!("\t{label}=unk"),
            }
        }
        s
    }
}

/// The relations of the words of a parse (by the words of its
/// [`Semantics`], from `start`).
pub struct WordRelations {
    /// Each word's own relation (`None` if there is none).
    pub relations: Vec<Option<FsPtr>>,
    /// The predicate-argument structure of each word's own relation.
    pub pas: Vec<Option<Pas>>,
    /// The word of the root's semantic head relation.
    pub head: Arg,
}

impl PasSpec {
    pub(crate) fn compile(ts: &TypeSystem, cf: &PasConfig) -> Result<PasSpec, String> {
        let path = |p: &str| parse_path(ts, p).map_err(|e| e.to_string());
        Ok(PasSpec {
            lex_spec: path(&cf.lex_spec)?,
            relations: cf
                .relations
                .iter()
                .map(|p| path(p))
                .collect::<Result<_, _>>()?,
            predicate: path(&cf.predicate)?,
            arguments: cf
                .arguments
                .iter()
                .map(|(f, l)| {
                    let f = ts
                        .feat_id(f)
                        .ok_or_else(|| format!("unknown feature `{f}`"))?;
                    Ok((f, l.clone()))
                })
                .collect::<Result<_, String>>()?,
            argument_position: path(&cf.argument_position)?,
            head: cf.head.as_deref().map(path).transpose()?,
            unknown: ts
                .type_id(&cf.unknown)
                .ok_or_else(|| format!("unknown type `{}`", cf.unknown))?,
            relation_suffix: cf.relation_suffix.clone(),
        })
    }

    /// The relations of the words of `sem` (in `store`).
    pub(crate) fn read(&self, store: &Store, sem: &Semantics) -> WordRelations {
        let relations: Vec<Option<FsPtr>> =
            sem.words.iter().map(|&w| self.relation(store, w)).collect();
        let pas = relations
            .iter()
            .map(|r| r.map(|r| self.pas(store, r)))
            .collect();
        let head = match self.head.as_ref().and_then(|p| node(store, sem.root, p)) {
            Some(r) => self.argument(store, r),
            None => Arg::Unknown,
        };
        WordRelations {
            relations,
            pas,
            head,
        }
    }

    /// The word's own relation.
    fn relation(&self, store: &Store, word: FsPtr) -> Option<FsPtr> {
        let lex = node(store, word, &self.lex_spec)?;
        let mut relations = Vec::new();
        for p in &self.relations {
            let Some(r) = node(store, word, p) else {
                continue;
            };
            match store.node(r) {
                Node::List { .. } => relations.extend(store.list_items(r)),
                _ => relations.push(r),
            }
        }
        relations.into_iter().find(|&r| {
            node(store, r, &self.predicate).is_some_and(|p| store.id(p) == store.id(lex))
        })
    }

    fn pas(&self, store: &Store, rel: FsPtr) -> Pas {
        let name = store.type_system().type_name(store.type_of(rel));
        let pred = name
            .strip_suffix(self.relation_suffix.as_str())
            .unwrap_or(name)
            .to_string();
        let mut args = Vec::new();
        for (f, label) in &self.arguments {
            let arg = match store.feature(rel, *f) {
                Lookup::NotAppropriate => continue,
                Lookup::Implicit(_) => Arg::Unknown,
                Lookup::Node(a) => self.argument(store, a),
            };
            args.push((label.clone(), arg));
        }
        Pas { pred, args }
    }

    /// The word of a relation (an argument), or unknown.
    fn argument(&self, store: &Store, rel: FsPtr) -> Arg {
        let ts = store.type_system();
        let t = store.type_of(rel);
        if t == self.unknown || !ts.children(t).is_empty() {
            return Arg::Unknown;
        }
        match node(store, rel, &self.argument_position).map(|p| store.node(p)) {
            Some(Node::Int(i)) => Arg::Word(i as usize),
            _ => Arg::Unknown,
        }
    }
}
