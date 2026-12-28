//! The analysis of a sentence, from the supertagger's scores to its parses:
//! the policy of the parser.
//!
//! [`Parser::parse_supertagged`] parses with the narrowest beam of lexical
//! entries that gives a parse, and makes the forest to analyse
//! ([`Forest::of_chart`]).  The disambiguation model then scores the links
//! of the forest, and [`Parser::analyze`] takes the best parse (or the n
//! best) whose semantics can be built, or else the best fragmental parse.

use hpsg_grammar::EvalError;

use crate::analysis::{Analysis, FragmentalAnalysis, NoSemantics};
use crate::chart::{Parser, Status};
use crate::forest::Forest;
use crate::package::Word;
use crate::semantics::SemError;

/// A sentence parsed with the supertagger's scores: its parse status, the
/// forest to analyse (if any) and the number of wider beams tried.
pub struct BeamParse {
    pub status: Status,
    pub forest: Option<Forest>,
    pub widened: usize,
}

/// The settings of the analysis of a parsed sentence.
#[derive(Clone, Debug)]
pub struct AnalysisOptions {
    /// Derivations tried when the semantics cannot be built.
    pub max_tries: usize,
    /// A fragmental parse of a sentence without a parse, or whose
    /// derivations all fail in semantics.
    pub fragments: bool,
    /// The cost of each fragment (in scores of the model).
    pub fragment_penalty: f64,
    /// The n best parses (1: the best).
    pub nbest: usize,
}

/// Why a sentence has no analysis.
#[derive(Debug)]
pub enum Failure {
    /// The parse status (not `Success`).
    Parse(Status),
    /// No derivation's semantics could be built.
    Semantics(NoSemantics),
}

/// The analysis of a sentence.
pub enum Outcome {
    /// Its best parses whose semantics could be built, best first (one
    /// unless n-best).
    Parsed(Vec<Analysis>),
    Fragmental(FragmentalAnalysis),
    Failed(Failure),
}

pub struct SentenceAnalysis {
    pub outcome: Outcome,
    /// Derivations (and fragmental parses) tried before, whose semantics failed.
    pub retries: usize,
}

impl Parser {
    /// Parses a sentence tagged by the supertagger, with the narrowest beam
    /// that gives a parse.  `logp` has a row of `labels` scores per word, log
    /// p relative to the best label of the word, also the scores of the beam
    /// of each cell; `label_template` is the template of each label (None:
    /// not a template of the grammar).  For each beta of `betas` (narrowest
    /// first), the lexical entries of each word are its labels with log p >=
    /// log beta; a wider beam is tried after "no parse" or an unknown word
    /// (a beam giving the same entries is skipped), not after a limit.  The
    /// forest is that of [`Forest::of_chart`].
    ///
    /// Panics if `betas` is empty.
    pub fn parse_supertagged(
        &mut self,
        logp: &[f32],
        labels: usize,
        label_template: &[Option<u32>],
        betas: &[f64],
        fragments: bool,
    ) -> Result<BeamParse, EvalError> {
        assert!(!betas.is_empty(), "parse_supertagged without a beta");
        let pkg = self.package.clone();
        let rows: Vec<&[f32]> = logp.chunks(labels.max(1)).collect();
        let mut prev: Option<Vec<Vec<u32>>> = None;
        let mut widened = 0;
        let mut result = None;
        for (k, &beta) in betas.iter().enumerate() {
            let threshold = beta.ln() as f32; // as torch compares float32 with a float
            let cands: Vec<Vec<u32>> = rows
                .iter()
                .map(|row| {
                    (0..labels as u32)
                        .filter(|&j| row[j as usize] >= threshold)
                        .collect()
                })
                .collect();
            if prev.as_ref() == Some(&cands) {
                continue;
            }
            widened += (k > 0) as usize;
            // the entries of each word, with their log p
            let (lexical, scores): (Vec<Vec<u32>>, Vec<Vec<f32>>) = cands
                .iter()
                .zip(&rows)
                .map(|(c, row)| {
                    c.iter()
                        .filter_map(|&j| label_template[j as usize].map(|t| (t, row[j as usize])))
                        .unzip()
                })
                .unzip();
            let refs: Vec<&[u32]> = lexical.iter().map(Vec::as_slice).collect();
            let srefs: Vec<&[f32]> = scores.iter().map(Vec::as_slice).collect();
            let chart = self.parse_scored(&refs, Some(&srefs))?;
            let status = chart.status;
            result = Some((status, Forest::of_chart(&pkg, &chart, fragments)));
            if !matches!(status, Status::NoParse | Status::UnknownWord(_)) {
                break;
            }
            prev = Some(cands);
        }
        let (status, forest) = result.unwrap_or((Status::NoParse, None));
        Ok(BeamParse {
            status,
            forest,
            widened,
        })
    }

    /// The analysis of a parsed sentence (`status` and its `forest`, see
    /// [`Forest::of_chart`]) by the scores of the forest's links: if it was
    /// parsed, its best derivation whose semantics can be built (see
    /// [`Parser::best_semantics`]) or its n best; without one, its best
    /// fragmental parse if `options.fragments`.  The error is one of the
    /// grammar's configuration or of the program (see
    /// [`SemError::is_derivation_failure`]), not a failure of the sentence.
    /// The feature structures of the parser's last sentence are dropped.
    pub fn analyze(
        &mut self,
        words: &[Word],
        status: Status,
        forest: &Forest,
        scores: &[f64],
        options: &AnalysisOptions,
    ) -> Result<SentenceAnalysis, SemError> {
        self.reset_store();
        let max_tries = options.max_tries;
        let (failure, mut retries) = if status != Status::Success {
            (Failure::Parse(status), 0)
        } else {
            let analyses = if options.nbest > 1 {
                self.nbest_semantics(words, forest, scores, options.nbest, max_tries)
            } else {
                self.best_semantics(words, forest, scores, max_tries).map(|a| vec![a])
            };
            match analyses {
                Ok(analyses) => {
                    let retries = analyses.last().map_or(0, |a| a.retries);
                    return Ok(SentenceAnalysis {
                        outcome: Outcome::Parsed(analyses),
                        retries,
                    });
                }
                Err(NoSemantics::Error(e)) => return Err(e),
                Err(e) => {
                    let tried = e.tried();
                    (Failure::Semantics(e), tried)
                }
            }
        };
        if options.fragments {
            match self.best_fragments(words, forest, scores, options.fragment_penalty, max_tries) {
                Ok(a) => {
                    retries += a.retries;
                    return Ok(SentenceAnalysis {
                        outcome: Outcome::Fragmental(a),
                        retries,
                    });
                }
                Err(NoSemantics::Error(e)) => return Err(e),
                Err(e) => retries += e.tried(),
            }
        }
        Ok(SentenceAnalysis {
            outcome: Outcome::Failed(failure),
            retries,
        })
    }
}
