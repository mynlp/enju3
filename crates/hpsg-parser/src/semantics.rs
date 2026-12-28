//! Semantics: the rules applied again along a derivation tree with the full
//! signs (the second stage, see docs/grammar-format.md).
//!
//! What the parser needs to know about the grammar is in `[semantics]` of
//! `grammar.toml`: the description added to a lexical entry, and the paths
//! from a mother to its daughters, by which the words' signs are found in the
//! root sign.  What the signs mean (e.g. their predicate-argument
//! structures) is not the parser's business.

use std::fmt;

use hpsg_grammar::{EvalError, Phase};
use tfs_core::{FsPtr, Lookup, Step, fs};
use tfs_text::fs_to_string;

use crate::chart::Parser;
use crate::package::Word;
use crate::tree::Tree;

/// Mothers kept for each node; a rule may yield several (disjunctive goals).
const MAX_MOTHERS: usize = 16;

#[derive(Debug)]
pub enum SemError {
    /// The grammar has no `[semantics]`.
    NotConfigured,
    UnknownTemplate(String),
    UnknownRule(String),
    /// A node of the tree has a different number of daughters than its rule.
    Arity {
        rule: String,
        daughters: usize,
    },
    /// The tree and the sentence differ in length.
    Length,
    /// A word has no value of a property that the lexical description
    /// names (`{name}`, see [`crate::SemanticsConfig::lexical`]).
    MissingField {
        word: usize,
        name: String,
    },
    /// The lexical description does not parse or does not unify with the template.
    Lexical {
        word: usize,
        message: String,
    },
    /// The rule fails with the full signs, although it applies to the
    /// restricted signs of parsing (the decoder then tries the next best
    /// derivation: see the `analysis` module).
    RuleFailed {
        rule: String,
        start: usize,
        end: usize,
        /// The node of the rule application in the derivation tree, in
        /// pre-order (the root's is 0).
        node: usize,
    },
    /// The full sign does not satisfy the root condition.
    Root,
    Eval(EvalError),
}

impl fmt::Display for SemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SemError::NotConfigured => write!(f, "no [semantics] in the grammar configuration"),
            SemError::UnknownTemplate(t) => write!(f, "unknown template `{t}`"),
            SemError::UnknownRule(r) => write!(f, "unknown rule `{r}`"),
            SemError::Arity { rule, daughters } => {
                write!(f, "rule `{rule}` applied to {daughters} daughters")
            }
            SemError::Length => write!(f, "the tree does not cover the sentence"),
            SemError::MissingField { word, name } => {
                write!(
                    f,
                    "word {word} has no `{name}` (named in [semantics] lexical)"
                )
            }
            SemError::Lexical { word, message } => write!(f, "word {word}: {message}"),
            SemError::RuleFailed {
                rule, start, end, ..
            } => {
                write!(f, "{rule} fails with full signs on words {start}..{end}")
            }
            SemError::Root => write!(f, "the full sign does not satisfy the root condition"),
            SemError::Eval(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SemError {}

impl SemError {
    /// Whether this is a failure of the derivation, whose analysis is then
    /// left (the next best may succeed); the others are errors of the
    /// grammar's configuration or of the program.
    pub fn is_derivation_failure(&self) -> bool {
        matches!(
            self,
            SemError::RuleFailed { .. } | SemError::Root | SemError::Lexical { .. }
        )
    }
}

impl From<EvalError> for SemError {
    fn from(e: EvalError) -> Self {
        SemError::Eval(e)
    }
}

/// The full signs of a derivation.
pub struct Semantics {
    /// The root sign in the parser's store.
    pub root: FsPtr,
    /// The position of its first word in the sentence (0 but for a fragment);
    /// the vectors below are by words from there.
    pub start: usize,
    /// Each word's sign within the root.
    pub words: Vec<FsPtr>,
}

impl Parser {
    /// Builds the full signs along `tree` for `words`.
    pub fn semantics(&mut self, words: &[Word], tree: &Tree) -> Result<Semantics, SemError> {
        if tree.len() != words.len() {
            return Err(SemError::Length);
        }
        self.semantics_at(words, tree, 0, true)
    }

    /// The semantics of a fragment, a subtree over the words from `start`
    /// (without the root condition).
    pub fn fragment_semantics(
        &mut self,
        words: &[Word],
        tree: &Tree,
        start: usize,
    ) -> Result<Semantics, SemError> {
        if start + tree.len() > words.len() {
            return Err(SemError::Length);
        }
        self.semantics_at(words, tree, start, false)
    }

    fn semantics_at(
        &mut self,
        words: &[Word],
        tree: &Tree,
        start: usize,
        root_condition: bool,
    ) -> Result<Semantics, SemError> {
        let pkg = self.package.clone();
        if pkg.semantics.is_none() {
            return Err(SemError::NotConfigured);
        }
        let mut at = TreePosition {
            word: start,
            node: 0,
        };
        let (signs, paths) = self.build(words, tree, &mut at)?;
        let mut root = None;
        for s in signs {
            if !root_condition
                || pkg
                    .grammar
                    .is_root(&mut self.u, &mut self.store, Phase::Full, s)?
            {
                root = Some(s);
                break;
            }
        }
        let root = root.ok_or(SemError::Root)?;
        let word_signs: Vec<FsPtr> = paths
            .iter()
            .map(|p| node(&self.store, root, p).expect("word sign in the root"))
            .collect();
        Ok(Semantics {
            root,
            start,
            words: word_signs,
        })
    }

    /// The full signs of a subtree over the words from `start` of the
    /// sentence `words` (the alternatives, without the root condition), for
    /// examining the grammar.
    pub fn full_signs(
        &mut self,
        words: &[Word],
        tree: &Tree,
        start: usize,
    ) -> Result<Vec<FsPtr>, SemError> {
        if self.package.semantics.is_none() {
            return Err(SemError::NotConfigured);
        }
        if start + tree.len() > words.len() {
            return Err(SemError::Length);
        }
        let mut at = TreePosition {
            word: start,
            node: 0,
        };
        Ok(self.build(words, tree, &mut at)?.0)
    }

    /// Signs of a subtree (alternatives) and the path from it to each word's
    /// sign; `at` is the position of the subtree, moved past it.
    fn build(
        &mut self,
        words: &[Word],
        tree: &Tree,
        at: &mut TreePosition,
    ) -> Result<(Vec<FsPtr>, Vec<Vec<Step>>), SemError> {
        let node = at.node;
        at.node += 1;
        let pkg = self.package.clone();
        let sem = pkg.semantics.as_ref().unwrap();
        match tree {
            Tree::Lexical(name) => {
                let i = at.word;
                at.word += 1;
                let t = pkg
                    .template_id(name)
                    .ok_or_else(|| SemError::UnknownTemplate(name.clone()))?;
                let w = &words[i];
                let src = substitute(&sem.lexical, |key| match key {
                    "surface" => Some(quote(&w.surface)),
                    "template" => Some(quote(name)),
                    "position" => Some(i.to_string()),
                    key => w.get(key).map(quote),
                })
                .map_err(|name| SemError::MissingField { word: i, name })?;
                let lexical =
                    tfs_text::parse_fs(&mut self.store, &mut self.u, &src).map_err(|e| {
                        SemError::Lexical {
                            word: i,
                            message: e.to_string(),
                        }
                    })?;
                let template = pkg.full_templates[t as usize];
                let sign = fs::unify(&mut self.u, &mut self.store, template, lexical).ok_or_else(
                    || SemError::Lexical {
                        word: i,
                        message: format!("{src} does not unify with {name}"),
                    },
                )?;
                Ok((vec![sign], vec![Vec::new()]))
            }
            Tree::Rule(name, dtrs) => {
                let start = at.word;
                let r = (pkg.grammar.rule_index(name))
                    .ok_or_else(|| SemError::UnknownRule(name.clone()))?;
                let rule = &pkg.grammar.rules()[r];
                if dtrs.len() != rule.arity {
                    return Err(SemError::Arity {
                        rule: name.clone(),
                        daughters: dtrs.len(),
                    });
                }
                let mut alternatives: Vec<Vec<FsPtr>> = vec![Vec::new()];
                let mut paths = Vec::new();
                for (d, dtr) in dtrs.iter().enumerate() {
                    let (signs, sub) = self.build(words, dtr, at)?;
                    alternatives = alternatives
                        .iter()
                        .flat_map(|a| signs.iter().map(move |&s| [a.as_slice(), &[s]].concat()))
                        .collect();
                    let to_dtr = &sem.daughter_paths[r][d];
                    paths.extend(sub.into_iter().map(|p| [to_dtr.as_slice(), &p].concat()));
                }
                let mut mothers = Vec::new();
                for a in alternatives {
                    let ms =
                        pkg.grammar
                            .apply(&mut self.u, &mut self.store, rule, Phase::Full, &a)?;
                    mothers.extend(ms);
                    if mothers.len() >= MAX_MOTHERS {
                        mothers.truncate(MAX_MOTHERS);
                        break;
                    }
                }
                if mothers.is_empty() {
                    return Err(SemError::RuleFailed {
                        rule: name.clone(),
                        start,
                        end: at.word,
                        node,
                    });
                }
                Ok((mothers, paths))
            }
        }
    }

    /// A feature structure of the parser's store (e.g. a sign of
    /// [`Semantics`]), as a string (for debugging).
    pub fn sign_to_string(&self, fs: FsPtr) -> String {
        fs_to_string(&self.store, fs)
    }
}

/// A node of a derivation with its full sign (see [`Parser::node_signs`]).
#[derive(Clone, Debug)]
pub struct NodeSign {
    /// The words `start..end` of the sentence.
    pub start: usize,
    pub end: usize,
    /// The rule's name, or the template's of a word.
    pub name: String,
    /// Whether it is a word (a lexical entry).
    pub lexical: bool,
    /// The sign, in the parser's store (within the root sign).
    pub sign: FsPtr,
}

impl Parser {
    /// The nodes of the derivation `tree` with their signs in its semantics
    /// `sem` (built along `tree` by [`Parser::semantics`] or
    /// [`Parser::fragment_semantics`]), in pre-order (the root first): found
    /// in the root sign by the paths of `[semantics] daughters`.
    pub fn node_signs(&self, tree: &Tree, sem: &Semantics) -> Result<Vec<NodeSign>, SemError> {
        let pkg = self.package.clone();
        let mut out = Vec::new();
        let mut at = sem.start;
        self.walk_signs(&pkg, tree, sem.root, &[], &mut at, &mut out)?;
        Ok(out)
    }

    fn walk_signs(
        &self,
        pkg: &crate::package::Package,
        tree: &Tree,
        root: FsPtr,
        path: &[Step],
        at: &mut usize,
        out: &mut Vec<NodeSign>,
    ) -> Result<(), SemError> {
        let sign = node(&self.store, root, path).ok_or(SemError::Length)?;
        let k = out.len();
        let start = *at;
        match tree {
            Tree::Lexical(name) => {
                *at += 1;
                out.push(NodeSign {
                    start,
                    end: *at,
                    name: name.clone(),
                    lexical: true,
                    sign,
                });
            }
            Tree::Rule(name, dtrs) => {
                let r = (pkg.grammar.rule_index(name))
                    .ok_or_else(|| SemError::UnknownRule(name.clone()))?;
                let paths = pkg.daughter_paths(r).ok_or(SemError::NotConfigured)?;
                out.push(NodeSign {
                    start,
                    end: start,
                    name: name.clone(),
                    lexical: false,
                    sign,
                });
                for (d, dtr) in dtrs.iter().enumerate() {
                    let p = [path, paths[d].as_slice()].concat();
                    self.walk_signs(pkg, dtr, root, &p, at, out)?;
                }
                out[k].end = *at;
            }
        }
        Ok(())
    }
}

/// The stored node at `path`, if it is expanded.
pub fn node(store: &tfs_core::Store, fs: FsPtr, path: &[Step]) -> Option<FsPtr> {
    match store.follow_path(fs, path) {
        Lookup::Node(n) => Some(n),
        _ => None,
    }
}

/// A position in a derivation tree while building its semantics: the next
/// word and the next node in pre-order.
struct TreePosition {
    word: usize,
    node: usize,
}

/// `text` with each `{key}` replaced by its `value`, in one pass (a value is
/// not searched again).  A key is a name (letters, digits and `_`); other
/// braces are left as they are.  The error is a key without a value.
fn substitute(text: &str, value: impl Fn(&str) -> Option<String>) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let key = rest[1..]
            .find('}')
            .map(|j| &rest[1..j + 1])
            .filter(|k| !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '_'));
        match key {
            Some(key) => {
                out.push_str(&value(key).ok_or_else(|| key.to_string())?);
                rest = &rest[key.len() + 2..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// A string literal of the text format (see `tfs_text::lexer`).
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out += "\\\"",
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            '\t' => out += "\\t",
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_are_replaced_once() {
        let value = |k: &str| match k {
            "surface" => Some("\"{base}\"".to_string()),
            "base" => Some("\"x\"".to_string()),
            _ => None,
        };
        assert_eq!(
            substitute("S\\{surface} & B\\{base} & {} { x} {", value),
            Ok("S\\\"{base}\" & B\\\"x\" & {} { x} {".to_string())
        );
        assert_eq!(
            substitute("A\\{base} & B\\{other}", value),
            Err("other".to_string())
        );
    }

    #[test]
    fn words_are_quoted_as_string_literals() {
        // a line break or tab in a word (from a list of words) is escaped:
        // the text format has no line break in a string
        assert_eq!(quote("a\nb\t\"c\\"), r#""a\nb\t\"c\\""#);
    }
}
