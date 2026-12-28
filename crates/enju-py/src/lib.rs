//! Python bindings of the parser: module `enju_parser`, for any grammar of
//! the parser's format.
//!
//! The Python side (the supertagger and the disambiguation model) chooses the
//! lexical entries and scores the links of the forest; the Rust side parses
//! and chooses the best derivations whose semantics can be built, with their
//! signs.
//!
//! ```python
//! g = enju_parser.Grammar("grammar.toml")
//! p = enju_parser.Parser(g, **settings)   # see enju.core.Options.parse_options
//! status, forest, parsed = p.parse(words, candidates)
//! ws = enju_parser.Workspace(g)
//! status, parses, retries = p.analyze(parsed, lexical, unary, binary, ws)
//! parses[0]["trees"][0]["sign"]            # the root's sign, a FeatureStructure
//! ```
//!
//! A word is a string (its surface form) or a dict of its properties:
//! `surface` and any others (strings), e.g. those named in `[semantics]
//! lexical` of the grammar.  For the training data of a disambiguation model,
//! `parse(..., gold=tree)` marks the links of the gold derivation in the
//! forest.
//!
//! With `parse(..., fragments=True)` a sentence without a parse (or cut short
//! by the edge or memory limit) also has a forest, of all its edges, and
//! `analyze` makes a fragmental parse of it; it also makes one when the
//! semantics of every derivation tried fails.
//!
//! The status of a sentence is `SUCCESS`, `FRAGMENTAL`, or why it has no
//! parse: the parser's limits (`TOO_LONG` for a sentence of too many words,
//! etc.), `TEXT_TOO_LONG` (a sentence too long for the supertagger's
//! encoder), `EMPTY_LINE` (a sentence without words) or `SEMANTICS_ERROR` (no
//! derivation's semantics could be built).  An error of the grammar's
//! configuration or of the program raises `RuntimeError` instead.
//!
//! `TypeSystem(path)` is a type system of a type file (or a grammar's,
//! `g.type_system`; see [`types`]), and `Workspace(g)` or `Workspace(ts)` a
//! mutable workspace of feature structures over it (see [`workspace`]).
//!
//! `parse` releases the GIL while it parses: sentences can be parsed in
//! several threads, each with its own `Parser` (a parser is used by one
//! thread at a time).
//!
//! The Enju grammar's own parts (its output, by its `[output]`) are in
//! [`enju`]: in Python, the module `enju_parser.enju`, with the base forms of
//! English words (python/enju_parser/morph.py).  The package `enju_parser`
//! has the rest of this module (`enju_parser._enju_parser`) and
//! `save_grammar` (python/enju_parser/grammar.py).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use hpsg_parser::{
    AnalysisOptions, CellBeam, Forest, ForestLink, NodeSign, Outcome, Package, ParseOptions,
    Semantics, Status, Tree, Word, failure_status, parse_status, status_message,
};
use pyo3::buffer::PyBuffer;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyString, PyTuple};
use tfs_core::Handle;

mod enju;
mod types;
mod workspace;

/// A grammar loaded from its `grammar.toml`, with the lexical templates of
/// `templates` (a file of `"name" := FS.` lines) instead of those it names, if
/// given.
#[pyclass(frozen, subclass)]
struct Grammar {
    pkg: Arc<Package>,
}

#[pymethods]
impl Grammar {
    #[new]
    #[pyo3(signature = (path, templates = None))]
    fn new(path: &str, templates: Option<&str>) -> PyResult<Self> {
        Ok(Grammar {
            pkg: Arc::new(load_package(path, templates)?),
        })
    }

    /// The grammar's type system.
    #[getter]
    fn type_system(&self) -> types::TypeSystem {
        types::TypeSystem {
            ts: self.pkg.ts.clone(),
        }
    }

    /// Names of the lexical templates.
    fn template_names(&self) -> Vec<String> {
        self.pkg.template_names.clone()
    }
}

/// A grammar's package (see `Grammar`).
fn load_package(path: &str, templates: Option<&str>) -> PyResult<Package> {
    Package::load_with_templates(Path::new(path), templates.map(Path::new))
        .map_err(|e| PyValueError::new_err(e.to_string()))
}

/// A parsed sentence: its words, forest and parse status, until its analysis
/// (with a parser of the same grammar).
#[pyclass(frozen)]
struct Parsed {
    words: Vec<Word>,
    forest: Forest,
    status: Status,
    package: Arc<Package>,
}

impl Parsed {
    /// An error unless `parser` is of the grammar that parsed the sentence.
    fn check_parser(&self, parser: &hpsg_parser::Parser) -> PyResult<()> {
        if Arc::ptr_eq(&self.package, &parser.package) {
            Ok(())
        } else {
            Err(PyValueError::new_err(
                "the sentence was parsed with another grammar (a Grammar object other than the parser's)",
            ))
        }
    }
}

/// What `Parser.parse_tagged` needs of the supertagger and the disambiguation
/// model: the supertagger's labels (template names) and the model's ids of
/// rules and of the (position, value) pairs of categories (`Vocab` of
/// forest_model.py; 0: unknown).
#[pyclass(frozen)]
struct ForestVocab {
    /// The template of each label of the supertagger (None: not in the grammar).
    label_template: Vec<Option<u32>>,
    /// The label of each template (-1: none).
    template_label: Vec<i32>,
    /// The model's id of each rule of the grammar.
    rule_id: Vec<i64>,
    /// The model's id of each value of each position of the categories.
    cat_value_id: Vec<HashMap<u32, i64>>,
}

#[pymethods]
impl ForestVocab {
    #[new]
    fn new(
        grammar: &Grammar,
        labels: Vec<String>,
        rules: HashMap<String, i64>,
        cat_values: HashMap<String, i64>,
    ) -> PyResult<Self> {
        let pkg = &grammar.pkg;
        let label_template: Vec<Option<u32>> = labels.iter().map(|l| pkg.template_id(l)).collect();
        let mut template_label = vec![-1; pkg.template_names.len()];
        for (j, t) in label_template.iter().enumerate() {
            if let Some(t) = *t {
                template_label[t as usize] = j as i32;
            }
        }
        let rule_id = pkg
            .grammar
            .rules()
            .iter()
            .map(|r| rules.get(&r.name).copied().unwrap_or(0))
            .collect();
        let mut cat_value_id: Vec<HashMap<u32, i64>> = Vec::new();
        for (k, id) in cat_values {
            let bad =
                || PyValueError::new_err(format!("category value {k:?} is not position:value"));
            let (p, v) = k.split_once(':').ok_or_else(bad)?;
            let (p, v): (usize, u32) =
                (p.parse().map_err(|_| bad())?, v.parse().map_err(|_| bad())?);
            if cat_value_id.len() <= p {
                cat_value_id.resize_with(p + 1, HashMap::new);
            }
            cat_value_id[p].insert(v, id);
        }
        Ok(ForestVocab {
            label_template,
            template_label,
            rule_id,
            cat_value_id,
        })
    }
}

impl ForestVocab {
    /// The forest as the arrays of `forest_arrays` (forest_model.py) that the
    /// model needs, with the vocabulary ids (`Vocab.index`), each the bytes of
    /// a little-endian array: `level`, `edge_cat` (int32, per edge), `span`
    /// (int32, (edge, 2)), `cat_ids` (int64, (category, positions)), `lex`
    /// (int32, (link, 3): mother, word, label or -1), `un` (int32, (link, 3):
    /// mother, rule, daughter), `bi` (int32, (link, 4): mother, rule, left,
    /// right), `rule_ids` (int64: the model's id of each rule numbered in
    /// `un` and `bi`) and `roots` (int32).
    fn arrays(&self, forest: &Forest) -> Vec<(&'static str, Vec<u8>)> {
        fn bytes<T: Copy, const N: usize>(
            xs: impl IntoIterator<Item = T>,
            f: fn(T) -> [u8; N],
        ) -> Vec<u8> {
            xs.into_iter().flat_map(f).collect()
        }
        let n = forest.edges.len();
        let mut level = vec![0i32; n];
        let (mut lex, mut un, mut bi) = (Vec::new(), Vec::new(), Vec::new());
        // the rules in the order they are first used, and their numbers
        let mut rules: Vec<u16> = Vec::new();
        let mut number: HashMap<u16, i32> = HashMap::new();
        let mut rule_number = |r: u16| {
            *number.entry(r).or_insert_with(|| {
                rules.push(r);
                rules.len() as i32 - 1
            })
        };
        for &(m, l) in &forest.links {
            match l {
                ForestLink::Lexical { template } => {
                    let label = self
                        .template_label
                        .get(template as usize)
                        .copied()
                        .unwrap_or(-1);
                    lex.extend([m as i32, forest.edges[m].start as i32, label]);
                }
                ForestLink::Unary { rule, dtr } => {
                    un.extend([m as i32, rule_number(rule), dtr as i32]);
                    level[m] = level[m].max(level[dtr] + 1);
                }
                ForestLink::Binary { rule, left, right } => {
                    bi.extend([m as i32, rule_number(rule), left as i32, right as i32]);
                    level[m] = level[m].max(level[left] + 1).max(level[right] + 1);
                }
            }
        }
        let mut rule_ids: Vec<i64> = rules.iter().map(|&r| self.rule_id[r as usize]).collect();
        if rule_ids.is_empty() {
            rule_ids.push(0);
        }
        let none = HashMap::new();
        let cat_ids = forest.cats.iter().flat_map(|c| {
            c.iter().enumerate().map(|(p, v)| {
                self.cat_value_id
                    .get(p)
                    .unwrap_or(&none)
                    .get(v)
                    .copied()
                    .unwrap_or(0)
            })
        });
        let edges = &forest.edges;
        vec![
            ("level", bytes(level, i32::to_le_bytes)),
            (
                "edge_cat",
                bytes(edges.iter().map(|e| e.cat as i32), i32::to_le_bytes),
            ),
            (
                "span",
                bytes(
                    edges.iter().flat_map(|e| [e.start as i32, e.end as i32]),
                    i32::to_le_bytes,
                ),
            ),
            ("cat_ids", bytes(cat_ids, i64::to_le_bytes)),
            ("lex", bytes(lex, i32::to_le_bytes)),
            ("un", bytes(un, i32::to_le_bytes)),
            ("bi", bytes(bi, i32::to_le_bytes)),
            ("rule_ids", bytes(rule_ids, i64::to_le_bytes)),
            (
                "roots",
                bytes(forest.roots.iter().map(|&r| r as i32), i32::to_le_bytes),
            ),
        ]
    }
}

/// A parser of a grammar.
#[pyclass]
struct Parser {
    parser: hpsg_parser::Parser,
}

#[pymethods]
impl Parser {
    /// The settings of parsing (`hpsg_parser::ParseOptions`; no defaults
    /// here, see `enju.core.Options`): `max_memory` in bytes, None for
    /// no limit of time, of constituents or of the beam.
    #[new]
    #[pyo3(signature = (grammar, *, max_sentence_length, max_edges, max_memory, max_seconds,
                        max_constituent_length, cell_beam_edges, cell_beam_width))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        grammar: &Grammar,
        max_sentence_length: usize,
        max_edges: usize,
        max_memory: usize,
        max_seconds: Option<f64>,
        max_constituent_length: Option<usize>,
        cell_beam_edges: Option<usize>,
        cell_beam_width: Option<f32>,
    ) -> PyResult<Self> {
        let options = ParseOptions {
            max_sentence_length,
            max_edges,
            max_store_cells: max_memory / tfs_core::Store::CELL_BYTES,
            max_seconds,
            max_constituent_length,
            cell_beam: CellBeam {
                width: cell_beam_width,
                edges: cell_beam_edges,
            },
        };
        let parser = hpsg_parser::Parser::with_options(grammar.pkg.clone(), options)
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(Parser { parser })
    }

    /// Parses a sentence with the given lexical entries (template names of
    /// each word; unknown names are ignored).  Returns the parse status, the
    /// forest (a dict: `status`, `words`, `cats` (the categories of the
    /// edges: their quick check vectors), `edges` ((start, end, category),
    /// daughters before mothers), `links` ((mother, "L", template), (mother,
    /// "U", rule, daughter) or (mother, "B", rule, left, right)), `roots`,
    /// `gold`, `chart_edges` and `store_cells`) and the parsed sentence for
    /// `analyze` (both None if not parsed, unless there may
    /// be fragments and `fragments` is set).  `words` as for `parse_tagged`.
    ///
    /// For the training data of a disambiguation model: `gold` is the gold
    /// derivation (a tree `(rule "template" ...)`), whose links in the
    /// forest are its `gold` (None if it is not in the forest); with
    /// `add_gold`, its lexical entries are added to the candidates.
    #[pyo3(signature = (words, candidates, fragments = false, gold = None, add_gold = false))]
    #[allow(clippy::type_complexity)]
    fn parse<'py>(
        &mut self,
        py: Python<'py>,
        words: &Bound<'py, PyAny>,
        candidates: Vec<Vec<String>>,
        fragments: bool,
        gold: Option<&str>,
        add_gold: bool,
    ) -> PyResult<(String, Option<Bound<'py, PyDict>>, Option<Parsed>)> {
        let words = words_of(words)?;
        if words.len() != candidates.len() {
            return Err(PyValueError::new_err("one list of candidates per word"));
        }
        let gold = gold
            .map(|t| Tree::parse(t).map_err(|e| PyValueError::new_err(format!("gold: {e}: {t}"))))
            .transpose()?;
        if let Some(t) = &gold
            && t.len() != words.len()
        {
            return Err(PyValueError::new_err(format!(
                "gold: a tree of {} words for {} words",
                t.len(),
                words.len()
            )));
        }
        let pkg = self.parser.package.clone();
        let mut lexical: Vec<Vec<u32>> = candidates
            .iter()
            .map(|c| c.iter().filter_map(|t| pkg.template_id(t)).collect())
            .collect();
        if let (Some(t), true) = (&gold, add_gold) {
            for (cands, name) in lexical.iter_mut().zip(t.leaves()) {
                if let Some(id) = pkg.template_id(name)
                    && !cands.contains(&id)
                {
                    cands.push(id);
                }
            }
        }
        let refs: Vec<&[u32]> = lexical.iter().map(Vec::as_slice).collect();
        let parser = &mut self.parser;
        // Without the GIL: other threads may run meanwhile.
        let (chart, forest) = py
            .allow_threads(|| -> Result<_, hpsg_grammar::EvalError> {
                let chart = parser.parse_lexical(&refs)?;
                let forest = match (&gold, chart.status) {
                    (Some(t), Status::Success) => Some(Forest::new(&pkg, &chart, Some(t))),
                    _ => Forest::of_chart(&pkg, &chart, fragments),
                };
                Ok((chart, forest))
            })
            .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        let Some(forest) = forest else {
            return Ok((status_message(chart.status).to_string(), None, None));
        };
        let d = PyDict::new(py);
        d.set_item("status", format!("{:?}", chart.status))?;
        d.set_item(
            "words",
            words.iter().map(|w| w.surface.clone()).collect::<Vec<_>>(),
        )?;
        d.set_item("cats", &forest.cats)?;
        d.set_item(
            "edges",
            forest
                .edges
                .iter()
                .map(|e| (e.start, e.end, e.cat))
                .collect::<Vec<_>>(),
        )?;
        let links = forest
            .links
            .iter()
            .map(|&(m, l)| -> PyResult<Bound<'py, PyTuple>> {
                let (kind, name) = l.label(&pkg);
                let mut items = vec![
                    m.into_pyobject(py)?.into_any(),
                    kind.into_pyobject(py)?.into_any(),
                    name.into_pyobject(py)?.into_any(),
                ];
                for d in l.daughters() {
                    items.push(d.into_pyobject(py)?.into_any());
                }
                PyTuple::new(py, items)
            })
            .collect::<PyResult<Vec<_>>>()?;
        d.set_item("links", PyList::new(py, links)?)?;
        d.set_item("roots", &forest.roots)?;
        d.set_item("gold", &forest.gold)?;
        // The size of the chart: its edges and the cells of the store used
        // (the measures of the limits max_edges and max_store_cells)
        d.set_item("chart_edges", chart.edges.len())?;
        d.set_item("store_cells", self.parser.store.len())?;
        Ok((
            status_message(chart.status).to_string(),
            Some(d),
            Some(Parsed {
                words,
                forest,
                status: chart.status,
                package: self.parser.package.clone(),
            }),
        ))
    }

    /// Parses a sentence tagged by the supertagger, with the narrowest beam
    /// that gives a parse.  `words`: each a string (its surface form) or a
    /// dict of its properties (`surface` and any others, strings: see
    /// `[semantics] lexical` of the grammar).  For each beta of `betas` (widest last),
    /// the lexical entries of each word are its labels with log p >= log beta
    /// (`logp`: a C-contiguous float32 buffer (words, labels), log p relative
    /// to the best label of the word, also the scores of the beam of each
    /// cell); a wider beam is tried after "no successful parse" or "lexical
    /// entry assignment error" (a beam giving the same entries is skipped).  The whole runs without the GIL.
    /// Returns the parse status, the forest as the arrays of
    /// `ForestVocab.arrays` (a dict with the numbers of `edges` and `cats` and
    /// the `cat_width` of the categories, None as for `parse`), the parsed
    /// sentence for `analyze` (None as for `parse`) and the number of wider
    /// beams tried.
    #[pyo3(signature = (words, logp, betas, vocab, fragments = false))]
    #[allow(clippy::type_complexity)]
    fn parse_tagged<'py>(
        &mut self,
        py: Python<'py>,
        words: &Bound<'py, PyAny>,
        logp: PyBuffer<f32>,
        betas: Vec<f64>,
        vocab: &Bound<'py, ForestVocab>,
        fragments: bool,
    ) -> PyResult<(String, Option<Bound<'py, PyDict>>, Option<Parsed>, usize)> {
        let words = words_of(words)?;
        if betas.is_empty() {
            return Err(PyValueError::new_err("betas: none given"));
        }
        let shape = logp.shape();
        if shape.len() != 2 || shape[0] != words.len() || !logp.is_c_contiguous() {
            return Err(PyValueError::new_err(
                "logp: a C-contiguous array (words, labels)",
            ));
        }
        let labels = shape[1];
        let vocab: &ForestVocab = vocab.get();
        if labels != vocab.label_template.len() {
            return Err(PyValueError::new_err(
                "logp: one column per label of the vocabulary",
            ));
        }
        let logp = logp.to_vec(py)?;
        let parser = &mut self.parser;
        let run = || -> Result<_, hpsg_grammar::EvalError> {
            let p = parser.parse_supertagged(
                &logp,
                labels,
                &vocab.label_template,
                &betas,
                fragments,
            )?;
            let arrays = p.forest.as_ref().map(|f| vocab.arrays(f));
            Ok((p.status, p.forest, arrays, p.widened))
        };
        // Without the GIL: other threads may run meanwhile.
        let (status, forest, arrays, widened) = py
            .allow_threads(run)
            .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
        let message = status_message(status).to_string();
        let (Some(forest), Some(arrays)) = (forest, arrays) else {
            return Ok((message, None, None, widened));
        };
        let d = PyDict::new(py);
        d.set_item("edges", forest.edges.len())?;
        d.set_item("cats", forest.cats.len())?;
        d.set_item("cat_width", forest.cats.first().map_or(0, Vec::len))?;
        for (name, b) in arrays {
            d.set_item(name, PyBytes::new(py, &b))?;
        }
        Ok((
            message,
            Some(d),
            Some(Parsed {
                words,
                forest,
                status,
                package: self.parser.package.clone(),
            }),
            widened,
        ))
    }

    /// The analysis of a parsed sentence: its best derivation by the scores
    /// of the links of each kind (in the order of the forest's links of that
    /// kind) whose semantics can be built (at most
    /// `max_tries` derivations are tried), or its `nbest` best ones; without
    /// one, its best fragmental parse if `fragments` (each fragment costing
    /// `fragment_penalty`).  The signs are copied into `workspace` (a
    /// `Workspace` over the grammar's type system).  The GIL is released but
    /// for making the dicts.
    ///
    /// Returns (status, parses, derivations tried before).  The status is
    /// `SUCCESS`, `FRAGMENTAL`, `SEMANTICS_ERROR` or that of the parse
    /// (`parsed`'s); the parses are none without an analysis, else the best
    /// first, each a dict: `score` and `trees`, one tree (several for a
    /// fragmental parse, left to right), each a dict: `tree` (the derivation,
    /// `(rule "template" ...)`), `start` and `end` (its words), `sign` (the
    /// root's sign, a `FeatureStructure` of `workspace`) and `nodes` (the
    /// nodes of the derivation in pre-order, the root first, each a dict:
    /// `name` (of the rule or the template), `lexical` (a word or not),
    /// `start`, `end` and `sign`).
    #[pyo3(signature = (parsed, lexical, unary, binary, workspace, max_tries = 10,
                        fragments = true, fragment_penalty = 2.0, nbest = 1))]
    #[allow(clippy::too_many_arguments)]
    fn analyze<'py>(
        &mut self,
        py: Python<'py>,
        parsed: &Parsed,
        lexical: Vec<f64>,
        unary: Vec<f64>,
        binary: Vec<f64>,
        workspace: Bound<'py, workspace::Workspace>,
        max_tries: usize,
        fragments: bool,
        fragment_penalty: f64,
        nbest: usize,
    ) -> PyResult<(String, Vec<Bound<'py, PyDict>>, usize)> {
        parsed.check_parser(&self.parser)?;
        let scores = link_scores(&parsed.forest, lexical, unary, binary)?;
        let options = AnalysisOptions {
            max_tries,
            fragments,
            fragment_penalty,
            nbest,
        };
        let (status, parses, retries) = {
            let mut ws = workspace.try_borrow_mut()?;
            let ws = &mut ws.ws;
            let parser = &mut self.parser;
            py.allow_threads(|| -> PyResult<_> {
                let runtime = |e: &dyn std::fmt::Display| PyRuntimeError::new_err(e.to_string());
                let words = &parsed.words;
                let analysis = parser
                    .analyze(words, parsed.status, &parsed.forest, &scores, &options)
                    .map_err(|e| runtime(&e))?;
                let mut trees_of = |trees: &[(&Tree, &Semantics)]| -> PyResult<Vec<TreeSigns>> {
                    trees
                        .iter()
                        .map(|(t, sem)| tree_signs(ws, parser, t, sem))
                        .collect()
                };
                let (status, parses) = match &analysis.outcome {
                    Outcome::Parsed(ps) => {
                        let mut out = Vec::new();
                        for a in ps {
                            out.push((a.score, trees_of(&[(&a.tree, &a.semantics)])?));
                        }
                        (parse_status::SUCCESS, out)
                    }
                    Outcome::Fragmental(a) => {
                        let ts: Vec<_> = a.fragments.iter().map(|(f, s)| (&f.tree, s)).collect();
                        (parse_status::FRAGMENTAL, vec![(a.score, trees_of(&ts)?)])
                    }
                    Outcome::Failed(f) => (failure_status(f), Vec::new()),
                };
                Ok((status, parses, analysis.retries))
            })?
        };
        let parses = parses
            .into_iter()
            .map(|(score, trees)| -> PyResult<Bound<'py, PyDict>> {
                let d = PyDict::new(py);
                d.set_item("score", score)?;
                let trees = trees
                    .into_iter()
                    .map(|t| t.into_dict(py, &workspace))
                    .collect::<PyResult<Vec<_>>>()?;
                d.set_item("trees", trees)?;
                Ok(d)
            })
            .collect::<PyResult<Vec<_>>>()?;
        Ok((status.to_string(), parses, retries))
    }
}

/// The input words of a sentence (see `Parser.parse_tagged`).
fn words_of(words: &Bound<'_, PyAny>) -> PyResult<Vec<Word>> {
    let bad = |i: usize, what: &str| {
        PyValueError::new_err(format!(
            "word {i}: {what} (a word is a string or a dict with `surface`)"
        ))
    };
    let mut out = Vec::new();
    for (i, w) in words.try_iter()?.enumerate() {
        let w = w?;
        if let Ok(s) = w.downcast::<PyString>() {
            out.push(Word::new(s.to_str()?));
        } else if let Ok(d) = w.downcast::<PyDict>() {
            let mut surface = None;
            let mut word = Word::default();
            for (k, v) in d.iter() {
                let k: String = k
                    .extract()
                    .map_err(|_| bad(i, "a key that is not a string"))?;
                let v: String = v
                    .extract()
                    .map_err(|_| bad(i, &format!("the value of `{k}` is not a string")))?;
                if k == "surface" {
                    surface = Some(v);
                } else {
                    word = word.with(k, v);
                }
            }
            word.surface = surface.ok_or_else(|| bad(i, "no `surface`"))?;
            out.push(word);
        } else {
            return Err(bad(i, "not a word"));
        }
    }
    Ok(out)
}

/// The scores of the links of a forest, in their order, from those of each
/// kind (in the order of the forest's links of that kind).
fn link_scores(
    forest: &Forest,
    lexical: Vec<f64>,
    unary: Vec<f64>,
    binary: Vec<f64>,
) -> PyResult<Vec<f64>> {
    let (mut l, mut u, mut b) = (lexical.into_iter(), unary.into_iter(), binary.into_iter());
    let scores = forest
        .links
        .iter()
        .map(|(_, link)| match link {
            ForestLink::Lexical { .. } => l.next(),
            ForestLink::Unary { .. } => u.next(),
            ForestLink::Binary { .. } => b.next(),
        })
        .collect::<Option<Vec<f64>>>()
        .ok_or_else(|| PyValueError::new_err("too few scores"))?;
    if l.next().is_some() || u.next().is_some() || b.next().is_some() {
        return Err(PyValueError::new_err("too many scores"));
    }
    Ok(scores)
}

/// A derivation of `Parser.analyze` with its signs copied into a workspace.
struct TreeSigns {
    tree: String,
    start: usize,
    end: usize,
    sign: Handle,
    /// (name, lexical, start, end, sign) of each node, in pre-order.
    nodes: Vec<(String, bool, usize, usize, Handle)>,
}

/// The signs of the nodes of a derivation (in `parser`'s store), copied
/// into `ws` (sharing their structure).
fn tree_signs(
    ws: &mut tfs_core::Workspace,
    parser: &hpsg_parser::Parser,
    tree: &Tree,
    sem: &Semantics,
) -> PyResult<TreeSigns> {
    let nodes: Vec<NodeSign> = parser
        .node_signs(tree, sem)
        .map_err(|e| PyRuntimeError::new_err(e.to_string()))?;
    let roots: Vec<_> = nodes.iter().map(|n| n.sign).collect();
    let copied = ws
        .import_all(&parser.store, &roots)
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let handles: Vec<Handle> = copied.into_iter().map(|n| ws.adopt(n)).collect();
    Ok(TreeSigns {
        tree: tree.to_string(),
        start: sem.start,
        end: sem.start + tree.len(),
        sign: handles[0],
        nodes: nodes
            .into_iter()
            .zip(handles)
            .map(|(n, h)| (n.name, n.lexical, n.start, n.end, h))
            .collect(),
    })
}

impl TreeSigns {
    fn into_dict<'py>(
        self,
        py: Python<'py>,
        ws: &Bound<'py, workspace::Workspace>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let d = PyDict::new(py);
        d.set_item("tree", self.tree)?;
        d.set_item("start", self.start)?;
        d.set_item("end", self.end)?;
        d.set_item("sign", workspace::fs_of(ws, self.sign))?;
        let nodes = self
            .nodes
            .into_iter()
            .map(
                |(name, lexical, start, end, h)| -> PyResult<Bound<'py, PyDict>> {
                    let n = PyDict::new(py);
                    n.set_item("name", name)?;
                    n.set_item("lexical", lexical)?;
                    n.set_item("start", start)?;
                    n.set_item("end", end)?;
                    n.set_item("sign", workspace::fs_of(ws, h))?;
                    Ok(n)
                },
            )
            .collect::<PyResult<Vec<_>>>()?;
        d.set_item("nodes", nodes)?;
        Ok(d)
    }
}

#[pymodule]
fn _enju_parser(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Grammar>()?;
    m.add_class::<Parser>()?;
    m.add_class::<Parsed>()?;
    m.add_class::<ForestVocab>()?;
    m.add_class::<types::TypeSystem>()?;
    m.add_class::<workspace::Workspace>()?;
    m.add_class::<workspace::Rules>()?;
    m.add_class::<workspace::Attempt>()?;
    m.add_class::<workspace::FeatureStructure>()?;
    m.add("TOO_LONG", status_message(Status::TooLong))?;
    m.add("SUCCESS", parse_status::SUCCESS)?;
    m.add("EMPTY_LINE", parse_status::EMPTY_LINE)?;
    m.add("TEXT_TOO_LONG", parse_status::TEXT_TOO_LONG)?;
    m.add("FRAGMENTAL", parse_status::FRAGMENTAL)?;
    m.add("SEMANTICS_ERROR", parse_status::SEMANTICS_ERROR)?;
    enju::register(m)
}
