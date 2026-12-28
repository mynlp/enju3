//! CKY parser for grammars of `hpsg-grammar`.
//!
//! The parser knows nothing about a particular grammar: it uses the rule
//! declarations, the root condition and the settings of the package's
//! `grammar.toml`.  The output of the parses of a grammar (what its signs
//! mean) is another crate's (e.g. `enju-output` for the Enju grammar).

pub mod analysis;
pub mod chart;
pub mod forest;
pub mod kbest;
pub mod package;
pub mod semantics;
pub mod sentence;
pub mod status;
pub mod tree;

pub use analysis::{Analysis, Fragment, FragmentalAnalysis, NoSemantics};
pub use chart::{
    CellBeam, Chart, Edge, EdgeId, InvalidOptions, Link, ParseOptions, Parser, Stats, Status,
};
pub use forest::{Forest, ForestEdge, ForestLink};
pub use kbest::KBest;
pub use package::{LoadError, Package, ParseConfig, SemanticsConfig, Word};
pub use semantics::{NodeSign, SemError, Semantics, node};
pub use sentence::{AnalysisOptions, BeamParse, Failure, Outcome, SentenceAnalysis};
pub use status::{failure_status, parse_status, status_message};
pub use tree::{Tree, contains, count_trees, derivation, some_tree};
