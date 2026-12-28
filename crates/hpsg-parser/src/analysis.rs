//! The analysis of a sentence from its forest: the best derivation (or the
//! n best, or the best fragmental parse) whose semantics can be built.
//!
//! Parsing does not see the features restricted away (CONT etc.), so a
//! derivation may fail when the semantics is built.  [`Parser::best_semantics`]
//! then drops the failing rule application and takes the next best derivation.

use crate::chart::Parser;
use crate::forest::Forest;
use crate::kbest::KBest;
use crate::package::Word;
use crate::semantics::{SemError, Semantics};
use crate::tree::Tree;

/// A fragment of a fragmental parse: the derivation of an edge from word
/// `start`, its links (mothers before daughters) and its score.
#[derive(Clone, Debug)]
pub struct Fragment {
    pub start: usize,
    pub tree: Tree,
    pub links: Vec<usize>,
    pub score: f64,
}

/// The best fragmental parse whose fragments' semantics could be built.
pub struct FragmentalAnalysis {
    pub fragments: Vec<(Fragment, Semantics)>,
    /// The sum of the fragments' scores.
    pub score: f64,
    /// Fragmental parses tried before (whose semantics failed).
    pub retries: usize,
}

/// Why no derivation of a forest gave an analysis.
#[derive(Debug)]
pub enum NoSemantics {
    /// No derivation (left): the forest has none, or all were dropped.
    NoDerivation,
    /// The derivations tried (the count) failed in semantics (see
    /// [`SemError::is_derivation_failure`]): the last failure.
    Failed(SemError, usize),
    /// An error of the grammar's configuration or of the program, not of a
    /// derivation: the analysis stops at once.
    Error(SemError),
}

impl NoSemantics {
    /// The derivations tried.
    pub fn tried(&self) -> usize {
        match self {
            NoSemantics::Failed(_, n) => *n,
            _ => 0,
        }
    }

    /// The error `e` of the semantics of the `tried`-th derivation: a
    /// failure of the derivation, or else an error that stops the analysis
    /// (`Err`).
    fn after(e: SemError, tried: usize) -> Result<NoSemantics, NoSemantics> {
        if e.is_derivation_failure() {
            Ok(NoSemantics::Failed(e, tried))
        } else {
            Err(NoSemantics::Error(e))
        }
    }
}

/// The best derivation whose semantics could be built.
pub struct Analysis {
    pub tree: Tree,
    pub semantics: Semantics,
    pub score: f64,
    /// Derivations tried before (whose semantics failed).
    pub retries: usize,
}

impl Parser {
    /// The best derivation of `forest` by `scores` whose semantics can be
    /// built: when a rule application fails with the full signs, it is
    /// dropped and the next best derivation is tried, at most `max_tries`
    /// times.  The error is the last failure.
    pub fn best_semantics(
        &mut self,
        words: &[Word],
        forest: &Forest,
        scores: &[f64],
        max_tries: usize,
    ) -> Result<Analysis, NoSemantics> {
        let pkg = self.package.clone();
        let mut banned = vec![false; forest.links.len()];
        let mut last = NoSemantics::NoDerivation;
        for retries in 0..max_tries {
            let Some((tree, links, score)) = forest.best(&pkg, scores, &banned) else {
                break;
            };
            match self.semantics(words, &tree) {
                Ok(semantics) => {
                    return Ok(Analysis {
                        tree,
                        semantics,
                        score,
                        retries,
                    });
                }
                Err(e) => {
                    // the failing link: the rule application over the span, or the root's
                    let culprit = match &e {
                        SemError::Root => links.first().copied(),
                        e => culprit(&links, e),
                    };
                    last = NoSemantics::after(e, retries + 1)?;
                    match culprit {
                        Some(i) => banned[i] = true,
                        None => break,
                    }
                }
            }
        }
        Err(last)
    }

    /// The `n` best derivations of `forest` by `scores` whose semantics can
    /// be built, best first: derivations are taken in order, skipping those
    /// whose semantics fails, until `n` are found or `max_tries` have failed.
    /// The error (when none is found) is the last failure.
    pub fn nbest_semantics(
        &mut self,
        words: &[Word],
        forest: &Forest,
        scores: &[f64],
        n: usize,
        max_tries: usize,
    ) -> Result<Vec<Analysis>, NoSemantics> {
        let pkg = self.package.clone();
        let mut kbest = KBest::new(forest, scores);
        let (mut out, mut last, mut failed) = (Vec::new(), NoSemantics::NoDerivation, 0);
        let mut k = 0;
        while out.len() < n && failed < max_tries {
            let Some((tree, _, score)) = kbest.get(&pkg, k) else {
                break;
            };
            k += 1;
            match self.semantics(words, &tree) {
                Ok(semantics) => out.push(Analysis {
                    tree,
                    semantics,
                    score,
                    retries: failed,
                }),
                Err(e) => {
                    failed += 1;
                    last = NoSemantics::after(e, failed)?;
                }
            }
        }
        if out.is_empty() { Err(last) } else { Ok(out) }
    }

    /// The best fragmental parse of `forest` by `scores` (each fragment
    /// costing `penalty`) whose fragments' semantics can be built: a rule
    /// application that fails with the full signs is dropped and the next
    /// best is tried, at most `max_tries` times.  The error is the last failure.
    pub fn best_fragments(
        &mut self,
        words: &[Word],
        forest: &Forest,
        scores: &[f64],
        penalty: f64,
        max_tries: usize,
    ) -> Result<FragmentalAnalysis, NoSemantics> {
        let pkg = self.package.clone();
        let mut banned = vec![false; forest.links.len()];
        let mut last = NoSemantics::NoDerivation;
        'tries: for retries in 0..max_tries {
            let Some((fragments, score)) =
                forest.best_fragments(&pkg, words.len(), scores, &banned, penalty)
            else {
                break;
            };
            let mut out = Vec::new();
            for f in fragments {
                match self.fragment_semantics(words, &f.tree, f.start) {
                    Ok(sem) => out.push((f, sem)),
                    Err(e) => {
                        let c = culprit(&f.links, &e);
                        last = NoSemantics::after(e, retries + 1)?;
                        match c {
                            Some(i) => {
                                banned[i] = true;
                                continue 'tries;
                            }
                            None => break 'tries,
                        }
                    }
                }
            }
            return Ok(FragmentalAnalysis {
                fragments: out,
                score,
                retries,
            });
        }
        Err(last)
    }
}

/// The link among `links` (those of a derivation in pre-order) of the rule
/// application that failed with `e`.
fn culprit(links: &[usize], e: &SemError) -> Option<usize> {
    match *e {
        SemError::RuleFailed { node, .. } => links.get(node).copied(),
        _ => None,
    }
}
