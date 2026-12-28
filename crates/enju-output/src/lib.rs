//! Output of the parses of the Enju grammar: its predicate-argument
//! structures, and the formats of Enju: XML, stand-off (the XML tags with
//! their byte offsets in the input text), JSON (the XML as an object),
//! predicate-argument relations (`enju -d`: one relation per line), and the
//! signs (JSON).
//!
//! The parser (`hpsg-parser`) builds the full signs of a parse (its
//! [`Semantics`]); this crate reads what they mean.  XML, stand-off and JSON
//! are written from one tree of elements (`cons` for phrases, `tok` for
//! words) built along a derivation tree from its semantics.  The paths, types
//! and labels come from `[output]` of `grammar.toml` (see [`OutputConfig`]).
//!
//! ```ignore
//! let mut pkg = Package::load(path)?;
//! let output = Arc::new(EnjuOutput::load(&mut pkg)?);   // before any parser
//! let mut parser = Parser::new(Arc::new(pkg));
//! let mut annotator = Annotator::new(output);
//! ```

mod annotate;
mod config;
mod pas;
mod write;

use hpsg_parser::{Package, Parser, Semantics};
use tfs_core::{FsPtr, Unifier};

pub use annotate::Annotator;
use config::Output;
pub use config::OutputConfig;
pub use hpsg_parser::{failure_status, status_message};
pub use pas::{Arg, Pas, PasConfig, WordRelations};

/// The output of a grammar: `[output]` of its `grammar.toml`, compiled.
pub struct EnjuOutput {
    out: Output,
}

impl EnjuOutput {
    /// Compiles `[output]` of the package's `grammar.toml`.  Its descriptions
    /// are added to the package's store, so this must be done before any
    /// parser of the package is made.
    pub fn load(pkg: &mut Package) -> Result<EnjuOutput, OutputError> {
        let table = (pkg.tables.get("output"))
            .ok_or_else(|| OutputError("no [output] in the grammar configuration".into()))?;
        let cf: OutputConfig =
            (table.clone().try_into()).map_err(|e| OutputError(format!("[output]: {e}")))?;
        let out = Output::compile(&cf, &mut pkg.store, &mut Unifier::new())
            .map_err(|e| OutputError(format!("[output]: {e}")))?;
        Ok(EnjuOutput { out })
    }

    /// The relations of the words of a parse: their predicate-argument
    /// structures.
    pub fn relations(&self, parser: &Parser, sem: &Semantics) -> WordRelations {
        self.out.pas.read(&parser.store, sem)
    }
}

// ---------------------------------------------------------------------------
// Elements

/// The kind of an element: a phrase or a word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ElementKind {
    Cons,
    Tok,
}

impl ElementKind {
    /// The tag of the output formats.
    pub fn tag(self) -> &'static str {
        match self {
            ElementKind::Cons => "cons",
            ElementKind::Tok => "tok",
        }
    }
}

/// A `cons` or `tok` element over words `start..end`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    pub kind: ElementKind,
    pub attrs: Vec<(String, String)>,
    pub start: usize,
    pub end: usize,
    pub children: Vec<Element>,
    /// The full sign of a `cons` (in the parser's store, until its next
    /// sentence), for the output of the signs.
    pub sign: Option<FsPtr>,
}

/// The output of one sentence: the `sentence` element's attributes and the
/// trees of elements: one if parsed, those of the fragments of a fragmental
/// parse, none if not parsed; and the predicate-argument relations of each tree.
#[derive(Clone, Debug)]
pub struct SentenceOutput {
    /// Its `parse_status` (also among the attributes).
    pub status: String,
    /// With the status [`parse_status::XML_ERROR`]: what of the parse the
    /// output's configuration does not cover (not in the formats written).
    pub reason: Option<String>,
    pub attrs: Vec<(String, String)>,
    pub trees: Vec<Element>,
    pub relations: Vec<Relations>,
}

/// The predicate-argument relations of a tree: its semantic head word, and
/// the predicate-argument structures of its words (by position).
#[derive(Clone, Debug)]
pub struct Relations {
    pub head: Arg,
    pub pas: Vec<(usize, Pas)>,
}

impl Relations {
    fn of(rels: &WordRelations, start: usize) -> Relations {
        Relations {
            head: rels.head.clone(),
            pas: (rels.pas.iter().enumerate())
                .filter_map(|(i, p)| p.as_ref().map(|p| (start + i, p.clone())))
                .collect(),
        }
    }
}

/// The input text of a sentence and the byte offsets of its words in it.
pub struct Text<'a> {
    pub text: &'a str,
    pub spans: &'a [(usize, usize)],
}

impl Text<'_> {
    fn span(&self, e: &Element) -> (usize, usize) {
        (self.spans[e.start].0, self.spans[e.end - 1].1)
    }
}

/// The `parse_status` of a sentence: those of the parser
/// ([`hpsg_parser::parse_status`]) and that of the output.
pub mod parse_status {
    pub use hpsg_parser::parse_status::*;
    /// The elements of the output could not be built.
    pub const XML_ERROR: &str = "XML encoding error";
}

/// An error of the configuration of the output or of the program, not of a
/// sentence (whose output then has the status `XML_ERROR`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputError(pub String);

impl std::fmt::Display for OutputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OutputError {}
