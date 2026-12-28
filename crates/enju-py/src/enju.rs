//! The Enju grammar's own parts: its output (by the `[output]` of its
//! `grammar.toml`; crate `enju_output`).  In Python, the module
//! `enju_parser.enju`:
//!
//! ```python
//! g = enju_parser.enju.EnjuGrammar("grammar.toml")   # an enju_parser.Grammar with its output
//! p = enju_parser.Parser(g, **settings)
//! out = enju_parser.enju.EnjuOutput(g)
//! status, forest, parsed = p.parse(words, candidates)   # the words with `base` and `pos`
//! status, outputs, retries = out.write(p, parsed, lexical, unary, binary, text, spans, offset)
//! ```
//!
//! Each output is a dict: `so`, `xml`, `json` (the XML as JSON, see
//! `SentenceOutput::write_json`), `dep` (as `enju -d`), `sign` (the signs in
//! JSON, see `SentenceOutput::write_signs`; None unless asked for by
//! `write(..., signs=True)`), `score`, and `relations`, the
//! predicate-argument relations of each tree (one, or one per fragment):
//! `{"head": word or None, "pas": [(word, predicate, [(label, word or
//! None)])]}` (None: an unknown argument).  With `nbest` > 1 there are up to
//! that many outputs, the best first, of the same sentence.  The status of a
//! sentence (its `parse_status`) is one of those of the parser, or
//! `XML_ERROR` (the output's configuration does not cover the parse).
//!
//! `write(..., workspace=ws)` also copies the signs of the phrases into `ws`:
//! each output's `sign_nodes` has the sign of each phrase (a
//! `FeatureStructure`) by its id (None without a workspace).  The copies take
//! time; without a workspace there are none.
//!
//! Several sentences may be parsed before their output (e.g. to score their
//! forests together); outputs are numbered in the order they are made (until
//! `reset_ids`).

use std::collections::HashMap;
use std::sync::Arc;

use enju_output::{Annotator, Arg, Element, EnjuOutput, SentenceOutput, Text, parse_status};
use hpsg_parser::{AnalysisOptions, Outcome, Word};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyDict;
use tfs_core::{Handle, Store};

use crate::{Grammar, Parsed, Parser, link_scores, load_package, workspace};

/// The Enju grammar: a `Grammar` with its output (`[output]` of its
/// `grammar.toml`, which it must have), compiled when it is loaded (before
/// any parser of it is made, as it adds to the grammar's store).
#[pyclass(frozen, extends = Grammar)]
struct EnjuGrammar {
    output: Arc<EnjuOutput>,
}

#[pymethods]
impl EnjuGrammar {
    #[new]
    #[pyo3(signature = (path, templates = None))]
    fn new(path: &str, templates: Option<&str>) -> PyResult<PyClassInitializer<Self>> {
        let mut pkg = load_package(path, templates)?;
        let output = EnjuOutput::load(&mut pkg)
            .map_err(|e| PyValueError::new_err(format!("{path}: {e}")))?;
        Ok(
            PyClassInitializer::from(Grammar { pkg: Arc::new(pkg) }).add_subclass(EnjuGrammar {
                output: Arc::new(output),
            }),
        )
    }
}

/// The output of the Enju grammar, written with a parser of it (used by one
/// thread at a time).  Sentences, phrases and words are numbered over the
/// document (until `reset_ids`).
#[pyclass(name = "EnjuOutput")]
struct Output {
    annotator: Annotator,
}

#[pymethods]
impl Output {
    #[new]
    fn new(grammar: PyRef<'_, EnjuGrammar>) -> Self {
        Output {
            annotator: Annotator::new(grammar.output.clone()),
        }
    }

    /// The output of a parsed sentence (`parsed` of `parser`, whose words
    /// have the properties `base` and `pos`): its best derivation by the
    /// scores of the links of each kind (in the order of the forest's links
    /// of that kind) whose semantics can be built (at most `max_tries`
    /// derivations are tried), or its `nbest` best ones.  Without one, its
    /// best fragmental parse if `fragments` (each fragment costing
    /// `fragment_penalty`).  `text` is the sentence, `spans` the offsets of
    /// the words in it, `offset` that of the sentence in the document;
    /// `signs`: also the output of the signs.  The GIL is released but for
    /// making the dicts.
    /// Returns (status, outputs, derivations tried before).
    #[pyo3(signature = (parser, parsed, lexical, unary, binary, text, spans, offset, max_tries = 10,
                        fragments = true, fragment_penalty = 2.0, nbest = 1, signs = false,
                        workspace = None))]
    #[allow(clippy::too_many_arguments)]
    fn write<'py>(
        &mut self,
        py: Python<'py>,
        parser: &Bound<'py, Parser>,
        parsed: &Parsed,
        lexical: Vec<f64>,
        unary: Vec<f64>,
        binary: Vec<f64>,
        text: &str,
        spans: Vec<(usize, usize)>,
        offset: usize,
        max_tries: usize,
        fragments: bool,
        fragment_penalty: f64,
        nbest: usize,
        signs: bool,
        workspace: Option<Bound<'py, workspace::Workspace>>,
    ) -> PyResult<(String, Vec<Bound<'py, PyDict>>, usize)> {
        let mut parser = parser.try_borrow_mut()?;
        let parser = &mut parser.parser;
        let mut ws = workspace.as_ref().map(|w| w.try_borrow_mut()).transpose()?;
        let ws = ws.as_deref_mut().map(|w| &mut w.ws);
        let annotator = &mut self.annotator;
        let (status, outs, tried) = py.allow_threads(|| {
            let options = AnalysisOptions {
                max_tries,
                fragments,
                fragment_penalty,
                nbest,
            };
            write_outputs(
                annotator, parser, parsed, lexical, unary, binary, text, &spans, offset, &options,
                signs, ws,
            )
        })?;
        let dicts = outs
            .into_iter()
            .map(|w| w.into_dict(py, workspace.as_ref()))
            .collect::<PyResult<Vec<_>>>()?;
        Ok((status, dicts, tried))
    }

    /// The output (a dict as those of `write`) of a sentence that was not
    /// parsed, with its status; `parser` (of the grammar) for the output of
    /// the signs.
    #[pyo3(signature = (parser, status, text, spans, offset, signs = false))]
    #[allow(clippy::too_many_arguments)]
    fn write_failure<'py>(
        &mut self,
        py: Python<'py>,
        parser: PyRef<'py, Parser>,
        status: &str,
        text: &str,
        spans: Vec<(usize, usize)>,
        offset: usize,
        signs: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let out = self.annotator.failure(status);
        let txt = Text {
            text,
            spans: &spans,
        };
        let store = signs.then_some(&parser.parser.store);
        let output = self.annotator.enju_output();
        Written::new(output, &[], &out, &txt, offset, None, store).into_dict(py, None)
    }

    /// Numbers sentences, phrases and words from 0 again.
    fn reset_ids(&mut self) {
        self.annotator.reset_ids();
    }
}

/// The outputs of a parsed sentence, written (see `Output.write`).
#[allow(clippy::too_many_arguments)]
fn write_outputs(
    annotator: &mut Annotator,
    parser: &mut hpsg_parser::Parser,
    parsed: &Parsed,
    lexical: Vec<f64>,
    unary: Vec<f64>,
    binary: Vec<f64>,
    text: &str,
    spans: &[(usize, usize)],
    offset: usize,
    options: &AnalysisOptions,
    signs: bool,
    ws: Option<&mut tfs_core::Workspace>,
) -> PyResult<(String, Vec<Written>, usize)> {
    parsed.check_parser(parser)?;
    let (words, forest) = (&parsed.words, &parsed.forest);
    let scores = link_scores(forest, lexical, unary, binary)?;
    if spans.len() != words.len() {
        return Err(PyValueError::new_err("one span per word"));
    }
    for &(s, e) in spans {
        if !(s <= e && text.is_char_boundary(s) && text.is_char_boundary(e)) {
            return Err(PyValueError::new_err(format!(
                "span ({s}, {e}): not a range of characters of the text"
            )));
        }
    }
    let txt = Text { text, spans };
    let runtime = |e: &dyn std::fmt::Display| PyRuntimeError::new_err(e.to_string());
    let analysis = parser
        .analyze(words, parsed.status, forest, &scores, options)
        .map_err(|e| runtime(&e))?;
    let outs = annotator
        .analysis(parser, words, &analysis)
        .map_err(|e| runtime(&e))?;
    let scores: Vec<Option<f64>> = match &analysis.outcome {
        Outcome::Parsed(parses) => parses.iter().map(|a| Some(a.score)).collect(),
        Outcome::Fragmental(a) => vec![Some(a.score)],
        Outcome::Failed(_) => vec![None],
    };
    let status = outs[0].status.to_string();
    let store = signs.then_some(&parser.store);
    let output = annotator.enju_output();
    let mut written: Vec<Written> = outs
        .iter()
        .zip(scores)
        .map(|(o, score)| Written::new(output, words, o, &txt, offset, score, store))
        .collect();
    if let Some(ws) = ws {
        for (w, o) in written.iter_mut().zip(&outs) {
            w.sign_nodes = Some(import_signs(ws, &parser.store, o)?);
        }
    }
    Ok((status, written, analysis.retries))
}

/// An output written: `so`, `xml`, `json`, `dep`, `sign` (with the parser's
/// store; else None), `score`, the relations and `sign_nodes`; as a dict, the relations
/// are `{"head": word or None, "pas": [(word, predicate, [(label, word or None)])]}`.
struct Written {
    so: String,
    xml: String,
    json: String,
    dep: String,
    sign: Option<String>,
    score: Option<f64>,
    relations: Vec<(Option<usize>, Vec<WordPas>)>,
    /// The node of each phrase's sign by its id, in the workspace given.
    sign_nodes: Option<Vec<(String, Handle)>>,
}

/// The signs of the elements of an output, by their ids, copied into a
/// workspace (sharing their structure).
fn import_signs(
    ws: &mut tfs_core::Workspace,
    store: &Store,
    out: &SentenceOutput,
) -> PyResult<Vec<(String, Handle)>> {
    fn walk(e: &Element, ids: &mut Vec<String>, roots: &mut Vec<tfs_core::FsPtr>) {
        if let Some(s) = e.sign {
            let id = e.attrs.iter().find(|(k, _)| k == "id");
            ids.push(id.map_or(String::new(), |(_, v)| v.clone()));
            roots.push(s);
        }
        for c in &e.children {
            walk(c, ids, roots);
        }
    }
    let (mut ids, mut roots) = (Vec::new(), Vec::new());
    for t in &out.trees {
        walk(t, &mut ids, &mut roots);
    }
    let nodes = (ws.import_all(store, &roots)).map_err(|e| PyValueError::new_err(e.to_string()))?;
    Ok(ids
        .into_iter()
        .zip(nodes)
        .map(|(id, n)| (id, ws.adopt(n)))
        .collect())
}

/// The predicate-argument structure of a word: (word, predicate, [(label,
/// word or None)]).
type WordPas = (usize, String, Vec<(String, Option<usize>)>);

impl Written {
    #[allow(clippy::too_many_arguments)]
    fn new(
        output: &EnjuOutput,
        words: &[Word],
        out: &SentenceOutput,
        txt: &Text,
        offset: usize,
        score: Option<f64>,
        store: Option<&Store>,
    ) -> Written {
        let (mut so, mut xml, mut json, mut dep) =
            (String::new(), String::new(), String::new(), String::new());
        let sign = store.map(|st| {
            let mut s = String::new();
            out.write_signs(&mut s, st, txt);
            s
        });
        out.write_so(&mut so, offset, txt);
        out.write_xml(&mut xml, txt);
        out.write_json(&mut json, txt);
        out.write_dep(&mut dep, output, words);
        let word = |a: &Arg| match a {
            Arg::Word(i) => Some(*i),
            Arg::Unknown => None,
        };
        let relations = out
            .relations
            .iter()
            .map(|r| {
                let pas = r
                    .pas
                    .iter()
                    .map(|(i, p)| {
                        let args = p.args.iter().map(|(l, a)| (l.clone(), word(a))).collect();
                        (*i, p.pred.clone(), args)
                    })
                    .collect();
                (word(&r.head), pas)
            })
            .collect();
        Written {
            so,
            xml,
            json,
            dep,
            sign,
            score,
            relations,
            sign_nodes: None,
        }
    }

    /// As a dict, with the signs as feature structures of `ws`.
    fn into_dict<'py>(
        self,
        py: Python<'py>,
        ws: Option<&Bound<'py, workspace::Workspace>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let relations = self
            .relations
            .into_iter()
            .map(|(head, pas)| -> PyResult<Bound<'_, PyDict>> {
                let d = PyDict::new(py);
                d.set_item("head", head)?;
                d.set_item("pas", pas)?;
                Ok(d)
            })
            .collect::<PyResult<Vec<_>>>()?;
        let d = PyDict::new(py);
        d.set_item("so", self.so)?;
        d.set_item("xml", self.xml)?;
        d.set_item("json", self.json)?;
        d.set_item("dep", self.dep)?;
        d.set_item("sign", self.sign)?;
        d.set_item("score", self.score)?;
        d.set_item("relations", relations)?;
        let sign_nodes = match (self.sign_nodes, ws) {
            (Some(v), Some(ws)) => Some(
                v.into_iter()
                    .map(|(id, h)| (id, workspace::fs_of(ws, h)))
                    .collect::<HashMap<_, _>>(),
            ),
            _ => None,
        };
        d.set_item("sign_nodes", sign_nodes)?;
        Ok(d)
    }
}

/// Adds the classes and the status of the Enju output to the module.
pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<EnjuGrammar>()?;
    m.add_class::<Output>()?;
    m.add("XML_ERROR", parse_status::XML_ERROR)?;
    Ok(())
}
