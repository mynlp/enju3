//! CKY parsing with packing of equivalent signs.
//!
//! - Cells are filled by increasing span length.  For a cell, binary rules
//!   combine every split; each (rule, left edge) is unified once into an
//!   *active edge*, against which right edges are quick-checked, so the
//!   check also sees what the left daughter implies for the right one.
//! - Unary rules are then applied to the cell's edges until no new edge
//!   appears.
//! - An edge whose sign is equivalent to an existing edge of the same cell
//!   is not added; its derivation becomes another link of that edge.  Signs
//!   are compared by their cells, as written by `copy_out`.
//! - With scores of the lexical entries and a [`CellBeam`], a filled cell
//!   (but the one spanning the sentence) keeps only its best edges by their
//!   inside scores; the others are not used by longer edges.

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hpsg_grammar::{EvalError, Phase};
use rustc_hash::FxHashMap;
use tfs_core::{FsPtr, QcValue, QuickCheck, Store, Unifier};

use crate::package::Package;
use crate::tree::Tree;

pub type EdgeId = u32;

/// An active edge and the quick check vector of its right daughter.
type ActiveEdge<'g> = (hpsg_grammar::Active<'g>, Vec<QcValue>);

/// How an edge was derived: its daughters are edges of the chart (`D` =
/// [`EdgeId`]), or of a forest ([`ForestLink`](crate::ForestLink)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Link<D = EdgeId> {
    Lexical { template: u32 },
    Unary { rule: u16, dtr: D },
    Binary { rule: u16, left: D, right: D },
}

impl<D: Copy> Link<D> {
    /// The daughters, left to right.
    #[inline]
    pub fn daughters(&self) -> impl Iterator<Item = D> + use<D> {
        let (a, b) = match *self {
            Link::Lexical { .. } => (None, None),
            Link::Unary { dtr, .. } => (Some(dtr), None),
            Link::Binary { left, right, .. } => (Some(left), Some(right)),
        };
        a.into_iter().chain(b)
    }

    /// The same link with the daughters mapped by `f`.
    pub fn map<E>(self, mut f: impl FnMut(D) -> E) -> Link<E> {
        match self {
            Link::Lexical { template } => Link::Lexical { template },
            Link::Unary { rule, dtr } => Link::Unary { rule, dtr: f(dtr) },
            Link::Binary { rule, left, right } => Link::Binary {
                rule,
                left: f(left),
                right: f(right),
            },
        }
    }

    /// The kind of the link (`L`, `U` or `B`) and the name of its template
    /// or rule (as in the forests of training data).
    pub fn label<'a>(&self, pkg: &'a Package) -> (&'static str, &'a str) {
        match *self {
            Link::Lexical { template } => ("L", &pkg.template_names[template as usize]),
            Link::Unary { rule, .. } => ("U", &pkg.grammar.rules()[rule as usize].name),
            Link::Binary { rule, .. } => ("B", &pkg.grammar.rules()[rule as usize].name),
        }
    }

    /// The tree of the link: a template, or a rule over the trees of the
    /// daughters by `dtr` (None if one of them has none).
    pub fn tree(&self, pkg: &Package, mut dtr: impl FnMut(D) -> Option<Tree>) -> Option<Tree> {
        Some(match *self {
            Link::Lexical { template } => {
                Tree::Lexical(pkg.template_names[template as usize].clone())
            }
            Link::Unary { rule, dtr: d } => Tree::Rule(
                pkg.grammar.rules()[rule as usize].name.clone(),
                vec![dtr(d)?],
            ),
            Link::Binary { rule, left, right } => Tree::Rule(
                pkg.grammar.rules()[rule as usize].name.clone(),
                vec![dtr(left)?, dtr(right)?],
            ),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Edge {
    pub start: usize,
    pub end: usize,
    /// The sign (parse phase), in the parser's store.
    pub sign: FsPtr,
    pub links: Vec<Link>,
    qc: Vec<QcValue>,
    /// The cells of the sign.
    cells: Range<u32>,
    /// The inside score: the best sum of the scores of the lexical entries
    /// of a derivation (with a beam; 0 without).
    pub score: f32,
}

/// The edges a cell keeps: those whose inside score is at most `width`
/// below the best one of the cell, and at least that of its `edges`-th best
/// (ties kept).  Both None: all.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CellBeam {
    pub width: Option<f32>,
    pub edges: Option<usize>,
}

impl CellBeam {
    pub fn is_off(&self) -> bool {
        self.width.is_none() && self.edges.is_none()
    }
}

/// Settings of parsing a sentence, of a run (not of the grammar): limits
/// that stop the rare sentence whose chart grows abnormally, and the beam of
/// each cell.  The parser has no defaults of its own: they are those of its
/// caller (`enju`'s `Options`); [`ParseOptions::unlimited`] is no limit.
#[derive(Clone, Debug, PartialEq)]
pub struct ParseOptions {
    pub max_sentence_length: usize,
    pub max_edges: usize,
    /// Limit of the parser's store (cells of 8 bytes); at most `Store::MAX_LEN`.
    pub max_store_cells: usize,
    /// Limit of the parsing time of a sentence, in seconds: the result then
    /// depends on the speed of the machine.
    pub max_seconds: Option<f64>,
    /// Limit of the length of a phrase that neither starts nor ends the
    /// sentence.  With it, parsing takes time linear in the length of the
    /// sentence, but a longer phrase inside the sentence (e.g. a long
    /// embedded clause) cannot be built.
    pub max_constituent_length: Option<usize>,
    /// The beam of each cell, with scores of the lexical entries
    /// ([`Parser::parse_scored`]).
    pub cell_beam: CellBeam,
}

impl ParseOptions {
    /// No limit but the store's, no beam.
    pub fn unlimited() -> Self {
        ParseOptions {
            max_sentence_length: usize::MAX,
            max_edges: usize::MAX,
            max_store_cells: Store::MAX_LEN,
            max_seconds: None,
            max_constituent_length: None,
            cell_beam: CellBeam::default(),
        }
    }

    /// The first setting out of its range, if any.
    pub fn check(&self) -> Result<(), InvalidOptions> {
        let bad = |s: String| Err(InvalidOptions(s));
        if self.max_store_cells > Store::MAX_LEN {
            let gib = |cells: usize| (cells * Store::CELL_BYTES) as f64 / (1u64 << 30) as f64;
            return bad(format!(
                "max_store_cells {} ({:.3} GiB) is over the store's limit {} ({:.3} GiB)",
                self.max_store_cells,
                gib(self.max_store_cells),
                Store::MAX_LEN,
                gib(Store::MAX_LEN)
            ));
        }
        if self.max_seconds.is_some_and(|s| s.is_nan() || s <= 0.0) {
            return bad(format!(
                "max_seconds {:?} is not positive",
                self.max_seconds.unwrap()
            ));
        }
        if self.max_constituent_length == Some(0) {
            return bad("max_constituent_length is 0".into());
        }
        if self.cell_beam.edges == Some(0) {
            return bad("cell_beam.edges is 0 (None: all edges)".into());
        }
        if self.cell_beam.width.is_some_and(|w| w.is_nan() || w < 0.0) {
            return bad(format!(
                "cell_beam.width {:?} is negative",
                self.cell_beam.width.unwrap()
            ));
        }
        Ok(())
    }
}

/// A setting of [`ParseOptions`] out of its range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidOptions(pub String);

impl std::fmt::Display for InvalidOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InvalidOptions {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// At least one edge spans the sentence and satisfies the root condition.
    Success,
    /// The chart was filled but no edge qualifies as a root.
    NoParse,
    /// Some word has no lexical entry.
    UnknownWord(usize),
    /// The sentence has no words.
    Empty,
    TooLong,
    EdgeLimit,
    /// The parsing time exceeded `max_seconds`.
    TimeLimit,
    /// The parser's store exceeded `max_store_cells`.
    StoreLimit,
}

/// The result of parsing one sentence.
pub struct Chart {
    pub n: usize,
    pub edges: Vec<Edge>,
    cells: Vec<Vec<EdgeId>>,
    /// Edges spanning the sentence that satisfy the root condition.
    pub roots: Vec<EdgeId>,
    pub status: Status,
    pub stats: Stats,
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub time: Duration,
    /// Quick checks that passed, i.e. unifications tried.
    pub attempts: u64,
    pub active_edges: u64,
    /// Derivations found (links), including packed ones.
    pub links: u64,
}

impl Edge {
    /// The quick check vector of the sign: a summary of its category.
    pub fn qc(&self) -> &[QcValue] {
        &self.qc
    }
}

impl Chart {
    fn cell_index(&self, i: usize, j: usize) -> usize {
        i * (self.n + 1) + j
    }

    /// Edges spanning words `i..j`.
    pub fn cell(&self, i: usize, j: usize) -> &[EdgeId] {
        &self.cells[self.cell_index(i, j)]
    }

    /// The edges kept in the cells (all but those pruned by a beam), in
    /// order.
    pub fn kept_edges(&self) -> Vec<EdgeId> {
        let mut es: Vec<EdgeId> = self.cells.iter().flatten().copied().collect();
        es.sort_unstable();
        es
    }
}

/// A parser for one thread: a copy of the package's store to work in, and
/// the settings of parsing.
pub struct Parser {
    pub package: Arc<Package>,
    pub store: Store,
    pub(crate) u: Unifier,
    base: usize,
    options: ParseOptions,
}

impl Parser {
    pub fn new(package: Arc<Package>) -> Self {
        let store = package.store.clone();
        let base = store.len();
        Parser {
            package,
            store,
            u: Unifier::new(),
            base,
            options: ParseOptions::unlimited(),
        }
    }

    /// Whether two feature structures of the parser's store unify.
    pub fn unifiable(&mut self, a: FsPtr, b: FsPtr) -> bool {
        tfs_core::fs::unifiable(&mut self.u, &self.store, a, b)
    }

    /// A parser with the settings `options` (checked).
    pub fn with_options(
        package: Arc<Package>,
        options: ParseOptions,
    ) -> Result<Self, InvalidOptions> {
        options.check()?;
        let mut parser = Parser::new(package);
        parser.options = options;
        Ok(parser)
    }

    pub fn options(&self) -> &ParseOptions {
        &self.options
    }

    /// Drops the feature structures made in the store since it was copied
    /// from the package (those of the last sentence).
    pub fn reset_store(&mut self) {
        self.store.truncate(self.base);
    }

    /// Parses with the given lexical entries (template ids) of each word,
    /// e.g. those chosen by a supertagger.
    pub fn parse_lexical(&mut self, lexical: &[&[u32]]) -> Result<Chart, EvalError> {
        self.parse_scored(lexical, None)
    }

    /// Parses as `parse_lexical`, with the scores of the lexical entries
    /// (`scores[i][k]` that of `lexical[i][k]`, e.g. its log probability)
    /// and the beam of each cell of the options.
    pub fn parse_scored(
        &mut self,
        lexical: &[&[u32]],
        scores: Option<&[&[f32]]>,
    ) -> Result<Chart, EvalError> {
        let limits = self.options.clone();
        let beam = if scores.is_some() {
            limits.cell_beam
        } else {
            CellBeam::default()
        };
        let start = Instant::now();
        self.reset_store();
        let n = lexical.len();
        let mut chart = Chart {
            n,
            edges: Vec::new(),
            cells: Vec::new(),
            roots: Vec::new(),
            status: Status::NoParse,
            stats: Stats::default(),
        };
        if n == 0 || n > limits.max_sentence_length {
            // (no cells: the table of a very long sentence would be large)
            chart.status = if n == 0 {
                Status::Empty
            } else {
                Status::TooLong
            };
            return Ok(chart);
        }
        chart.cells = vec![Vec::new(); (n + 1) * (n + 1)];
        let pkg = self.package.clone();
        let rules = pkg.grammar.rules();
        let mut fill = Fill {
            pkg: &pkg,
            binary: (0..rules.len()).filter(|&r| rules[r].arity == 2).collect(),
            unary: (0..rules.len()).filter(|&r| rules[r].arity == 1).collect(),
            actives: FxHashMap::default(),
            // A phrase inside the sentence is at most this long.
            max_inside: limits.max_constituent_length.unwrap_or(n),
        };
        'cells: for len in 1..=n {
            for i in 0..=n - len {
                let j = i + len;
                if 0 < i && j < n && len > fill.max_inside {
                    continue;
                }
                let mut cell = CellBuilder::default();
                if len == 1 {
                    if lexical[i].is_empty() {
                        chart.status = Status::UnknownWord(i);
                        break 'cells;
                    }
                    for &t in lexical[i] {
                        let cells = pkg.template_cells[t as usize].clone();
                        let link = Link::Lexical { template: t };
                        self.add_edge(&mut chart, &mut cell, i, j, cells, link);
                    }
                } else if !self.fill_binary(&mut fill, &mut chart, &mut cell, i, j)? {
                    chart.status = Status::StoreLimit;
                    break 'cells;
                }
                self.close_unary(&fill, &mut chart, &mut cell, i, j, start)?;
                if !beam.is_off() {
                    // the edges of words keep the scores of their entries
                    let b = if len > 1 && len < n {
                        beam
                    } else {
                        CellBeam::default()
                    };
                    prune(&mut chart, i, j, lexical, scores.unwrap(), b);
                }
                if let Some(status) = self.limit_reached(&chart, start) {
                    chart.status = status;
                    break 'cells;
                }
            }
        }
        if !matches!(
            chart.status,
            Status::UnknownWord(_) | Status::EdgeLimit | Status::StoreLimit | Status::TimeLimit
        ) {
            for e in chart.cell(0, n).to_vec() {
                let sign = chart.edges[e as usize].sign;
                if (pkg.grammar).is_root(&mut self.u, &mut self.store, Phase::Parse, sign)? {
                    chart.roots.push(e);
                }
            }
            chart.status = if chart.roots.is_empty() {
                Status::NoParse
            } else {
                Status::Success
            };
        }
        chart.stats.time = start.elapsed();
        Ok(chart)
    }

    /// Adds to the cell `i..j` the mothers of the binary rules over its
    /// splits whose daughters inside the sentence are not too long.  False
    /// if the store's limit is reached.
    fn fill_binary(
        &mut self,
        fill: &mut Fill<'_>,
        chart: &mut Chart,
        cell: &mut CellBuilder,
        i: usize,
        j: usize,
    ) -> Result<bool, EvalError> {
        let (pkg, n, max_inside) = (fill.pkg, chart.n, fill.max_inside);
        let ts = &pkg.ts;
        let rules = pkg.grammar.rules();
        let lo = if j < n {
            (i + 1).max(j.saturating_sub(max_inside))
        } else {
            i + 1
        };
        let hi = if 0 < i { j.min(i + max_inside + 1) } else { j };
        for k in lo..hi {
            let lefts = chart.cell(i, k).to_vec();
            let rights = chart.cell(k, j).to_vec();
            if rights.is_empty() {
                continue;
            }
            // Rules whose right daughter may be one of the right edges: only
            // these need an active edge.
            let right_ok: Vec<bool> = (fill.binary.iter())
                .map(|&r| {
                    rights.iter().any(|&rt| {
                        QuickCheck::compatible(ts, &pkg.rule_qc[r][1], &chart.edges[rt as usize].qc)
                    })
                })
                .collect();
            for &l in &lefts {
                for (b, &r) in fill.binary.iter().enumerate() {
                    if !right_ok[b]
                        || !QuickCheck::compatible(
                            ts,
                            &pkg.rule_qc[r][0],
                            &chart.edges[l as usize].qc,
                        )
                    {
                        continue;
                    }
                    // The active edge of (left edge, rule) is the same for
                    // every cell the left edge starts: made once per
                    // sentence, when a right edge may first complete it.
                    let entry = fill.actives.entry((l, r)).or_insert_with(|| {
                        chart.stats.attempts += 1;
                        let left_sign = chart.edges[l as usize].sign;
                        let active = pkg.grammar.activate(
                            &mut self.u,
                            &mut self.store,
                            &rules[r],
                            Phase::Parse,
                            left_sign,
                        )?;
                        chart.stats.active_edges += 1;
                        let right_qc = pkg.qc.vector(&self.store, active.right());
                        Some((active, right_qc))
                    });
                    let Some((active, right_qc)) = entry.as_ref() else {
                        continue;
                    };
                    for &rt in &rights {
                        if !QuickCheck::compatible(ts, right_qc, &chart.edges[rt as usize].qc) {
                            continue;
                        }
                        chart.stats.attempts += 1;
                        let right_sign = chart.edges[rt as usize].sign;
                        let mothers = (pkg.grammar).complete(
                            &mut self.u,
                            &mut self.store,
                            active,
                            right_sign,
                        )?;
                        if self.store.len() > self.options.max_store_cells {
                            return Ok(false);
                        }
                        for m in mother_cells(&mothers, self.store.len()) {
                            let link = Link::Binary {
                                rule: r as u16,
                                left: l,
                                right: rt,
                            };
                            self.add_edge(chart, cell, i, j, m, link);
                        }
                    }
                }
            }
        }
        Ok(true)
    }

    /// Applies the unary rules to the edges of the cell `i..j` until no new
    /// edge appears, or a limit is reached (parsing from `start`: unary
    /// rules may give new edges without end).
    fn close_unary(
        &mut self,
        fill: &Fill<'_>,
        chart: &mut Chart,
        cell: &mut CellBuilder,
        i: usize,
        j: usize,
        start: Instant,
    ) -> Result<(), EvalError> {
        let pkg = fill.pkg;
        let rules = pkg.grammar.rules();
        let mut queue = chart.cell(i, j).to_vec();
        while let Some(e) = queue.pop() {
            for &r in &fill.unary {
                if !QuickCheck::compatible(&pkg.ts, &pkg.rule_qc[r][0], &chart.edges[e as usize].qc)
                {
                    continue;
                }
                chart.stats.attempts += 1;
                let sign = chart.edges[e as usize].sign;
                let mothers = (pkg.grammar).apply(
                    &mut self.u,
                    &mut self.store,
                    &rules[r],
                    Phase::Parse,
                    &[sign],
                )?;
                for m in mother_cells(&mothers, self.store.len()) {
                    let link = Link::Unary {
                        rule: r as u16,
                        dtr: e,
                    };
                    if let Some(new) = self.add_edge(chart, cell, i, j, m, link) {
                        if self.limit_reached(chart, start).is_some() {
                            return Ok(());
                        }
                        queue.push(new);
                    }
                }
            }
        }
        Ok(())
    }

    /// The status of the limit of edges, store or time reached, if any.
    fn limit_reached(&self, chart: &Chart, start: Instant) -> Option<Status> {
        let limits = &self.options;
        if chart.edges.len() > limits.max_edges {
            Some(Status::EdgeLimit)
        } else if self.store.len() > limits.max_store_cells {
            Some(Status::StoreLimit)
        } else if (limits.max_seconds).is_some_and(|s| start.elapsed().as_secs_f64() > s) {
            Some(Status::TimeLimit)
        } else {
            None
        }
    }

    /// Adds an edge, or a link to an equivalent edge of the cell.  Returns
    /// the id of a new edge.
    fn add_edge(
        &mut self,
        chart: &mut Chart,
        cell: &mut CellBuilder,
        i: usize,
        j: usize,
        cells: Range<u32>,
        link: Link,
    ) -> Option<EdgeId> {
        chart.stats.links += 1;
        let hash = self.store.hash_cells(cells.clone());
        let same = cell.by_hash.entry(hash).or_default();
        for &e in same.iter() {
            let edge = &mut chart.edges[e as usize];
            if self.store.same_cells(edge.cells.clone(), cells.clone()) {
                if !edge.links.contains(&link) {
                    edge.links.push(link);
                }
                // A new sign at the end of the store is not needed.
                if cells.start as usize >= self.base && cells.end as usize == self.store.len() {
                    self.store.truncate(cells.start as usize);
                }
                return None;
            }
        }
        let id = chart.edges.len() as EdgeId;
        let sign = FsPtr(cells.start);
        let qc = self.package.qc.vector(&self.store, sign);
        chart.edges.push(Edge {
            start: i,
            end: j,
            sign,
            links: vec![link],
            qc,
            cells,
            score: 0.0,
        });
        same.push(id);
        let c = chart.cell_index(i, j);
        chart.cells[c].push(id);
        Some(id)
    }
}

/// Scores the edges of the filled cell `i..j` and keeps the best ones (see
/// [`CellBeam`]).
fn prune(
    chart: &mut Chart,
    i: usize,
    j: usize,
    lexical: &[&[u32]],
    scores: &[&[f32]],
    beam: CellBeam,
) {
    let c = chart.cell_index(i, j);
    let ids = std::mem::take(&mut chart.cells[c]);
    // Inside scores: the daughters of binary links are in shorter cells
    // (scored), those of unary links in this one (until no score changes).
    let lex_score = |w: usize, t: u32| -> f32 {
        lexical[w]
            .iter()
            .zip(scores[w].iter())
            .filter(|&(&u, _)| u == t)
            .map(|(_, &s)| s)
            .fold(f32::NEG_INFINITY, f32::max)
    };
    for &e in &ids {
        chart.edges[e as usize].score = f32::NEG_INFINITY;
    }
    loop {
        let mut changed = false;
        for &e in &ids {
            let edge = &chart.edges[e as usize];
            let s = edge
                .links
                .iter()
                .map(|l| match *l {
                    Link::Lexical { template } => lex_score(edge.start, template),
                    Link::Unary { dtr, .. } => chart.edges[dtr as usize].score,
                    Link::Binary { left, right, .. } => {
                        chart.edges[left as usize].score + chart.edges[right as usize].score
                    }
                })
                .fold(f32::NEG_INFINITY, f32::max);
            if s > chart.edges[e as usize].score {
                chart.edges[e as usize].score = s;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    if beam.is_off() {
        chart.cells[c] = ids;
        return;
    }
    let mut sorted: Vec<f32> = ids.iter().map(|&e| chart.edges[e as usize].score).collect();
    sorted.sort_unstable_by(|a, b| b.total_cmp(a));
    let mut floor = f32::NEG_INFINITY;
    if let (Some(w), Some(&best)) = (beam.width, sorted.first()) {
        floor = floor.max(best - w);
    }
    if let Some(&nth) = beam.edges.and_then(|k| sorted.get(k.max(1) - 1)) {
        floor = floor.max(nth);
    }
    chart.cells[c] = ids
        .into_iter()
        .filter(|&e| chart.edges[e as usize].score >= floor)
        .collect();
}

/// The cells of mothers written one after another, the last one ending at
/// `end`.
/// Relies on [`Grammar::apply`](hpsg_grammar::Grammar::apply) writing the
/// mothers one after another at the end of the store.
fn mother_cells(mothers: &[FsPtr], end: usize) -> impl Iterator<Item = Range<u32>> + '_ {
    debug_assert!(mothers.windows(2).all(|m| m[0].0 < m[1].0));
    debug_assert!(mothers.last().is_none_or(|m| (m.0 as usize) < end));
    let ends = mothers.iter().skip(1).map(|m| m.0).chain([end as u32]);
    mothers.iter().zip(ends).map(|(m, e)| m.0..e)
}

/// What filling the cells of a sentence's chart needs: the binary and the
/// unary rules (their indices), the active edges made, and the longest phrase
/// inside the sentence.
struct Fill<'a> {
    pkg: &'a Package,
    binary: Vec<usize>,
    unary: Vec<usize>,
    /// The active edge of (left edge, rule), or None if they do not unify.
    actives: FxHashMap<(EdgeId, usize), Option<ActiveEdge<'a>>>,
    max_inside: usize,
}

#[derive(Default)]
struct CellBuilder {
    by_hash: FxHashMap<u64, Vec<EdgeId>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_out_of_range_are_errors() {
        assert_eq!(ParseOptions::unlimited().check(), Ok(()));
        let bad = [
            ParseOptions {
                max_store_cells: Store::MAX_LEN + 1,
                ..ParseOptions::unlimited()
            },
            ParseOptions {
                max_seconds: Some(0.0),
                ..ParseOptions::unlimited()
            },
            ParseOptions {
                max_seconds: Some(f64::NAN),
                ..ParseOptions::unlimited()
            },
            ParseOptions {
                max_constituent_length: Some(0),
                ..ParseOptions::unlimited()
            },
            ParseOptions {
                cell_beam: CellBeam {
                    width: None,
                    edges: Some(0),
                },
                ..ParseOptions::unlimited()
            },
            ParseOptions {
                cell_beam: CellBeam {
                    width: Some(-1.0),
                    edges: None,
                },
                ..ParseOptions::unlimited()
            },
        ];
        for o in bad {
            assert!(o.check().is_err(), "{o:?}");
        }
    }
}
