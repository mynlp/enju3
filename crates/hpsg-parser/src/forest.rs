//! Parse forests for a disambiguation model, and the best derivation by the
//! scores of their links.
//!
//! A [`Forest`] has the edges of a chart that are reachable from its roots,
//! daughters before mothers, and their links; unary links that close a cycle
//! are dropped (those of a gold derivation are kept).  A grammar whose unary
//! rules give cycles (a sign from itself through a chain of them) is not
//! fully supported: the links dropped are those to the edges entered first
//! in the walk from the roots, so that besides the cyclic derivations some
//! derivations without a cycle through these edges are lost (every edge
//! keeps one).  The model scores each
//! link; the score of a derivation is the sum of the scores of its links.
//!
//! A sentence without a parse may still be covered by a sequence of edges, a
//! fragmental parse: [`Forest::whole`] keeps all edges of a chart, and
//! [`Forest::best_fragments`] takes the sequence with the best sum of scores,
//! each fragment costing `penalty`.

use rustc_hash::FxHashMap;

use crate::analysis::Fragment;
use crate::chart::{Chart, EdgeId, Link, Status};
use crate::package::Package;
use crate::tree::{Tree, derivation};

/// An edge of a forest: words `start..end` and the index of its category.
#[derive(Clone, Copy, Debug)]
pub struct ForestEdge {
    pub start: usize,
    pub end: usize,
    pub cat: usize,
}

/// A link of a forest; daughters are indices of forest edges.
pub type ForestLink = Link<usize>;

#[derive(Clone, Debug)]
pub struct Forest {
    /// Daughters before mothers.
    pub edges: Vec<ForestEdge>,
    /// Categories: the quick check vectors of the edges' signs.
    pub cats: Vec<Vec<u32>>,
    /// (mother, link), grouped by mother in the order of `edges`.
    pub links: Vec<(usize, ForestLink)>,
    pub roots: Vec<usize>,
    /// The links of the gold derivation, if it was given and is in the forest.
    pub gold: Option<Vec<usize>>,
}

impl Forest {
    /// The forest of a successfully parsed chart.
    pub fn new(pkg: &Package, chart: &Chart, gold: Option<&Tree>) -> Forest {
        Self::from_edges(pkg, chart, gold, chart.roots.clone())
    }

    /// The forest of all edges of a chart (but those pruned by a beam), also of one without a parse or
    /// cut short by a limit: for fragmental parses.
    pub fn whole(pkg: &Package, chart: &Chart) -> Forest {
        Self::from_edges(pkg, chart, None, chart.kept_edges())
    }

    /// The forest to analyse after parsing: that of the parses, or with
    /// `fragments` all edges of a chart without a parse or cut short by a
    /// limit (for a fragmental parse); None if there is nothing to analyse.
    pub fn of_chart(pkg: &Package, chart: &Chart, fragments: bool) -> Option<Forest> {
        match chart.status {
            Status::Success => Some(Forest::new(pkg, chart, None)),
            Status::NoParse | Status::EdgeLimit | Status::StoreLimit | Status::TimeLimit
                if fragments =>
            {
                Some(Forest::whole(pkg, chart))
            }
            _ => None,
        }
    }

    /// The forest of the edges reachable from `tops`.
    fn from_edges(pkg: &Package, chart: &Chart, gold: Option<&Tree>, tops: Vec<EdgeId>) -> Forest {
        // Gold links by edge, explored (and kept) first.
        let gold_links = gold.and_then(|t| derivation(pkg, chart, t));
        let first: FxHashMap<EdgeId, usize> = gold_links.iter().flatten().copied().collect();

        // Depth-first from the roots: daughters before mothers, cycles cut.
        let n = chart.edges.len();
        let mut state = vec![Visit::New; n];
        let mut order = Vec::new();
        let mut kept: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut roots = tops;
        if let Some(gl) = &gold_links {
            let r = gl[0].0;
            roots.retain(|&x| x != r);
            roots.insert(0, r);
        }
        for &r in &roots {
            if state[r as usize] == Visit::New {
                visit(r as usize, chart, &first, &mut state, &mut order, &mut kept);
            }
        }

        let index: FxHashMap<usize, usize> =
            order.iter().enumerate().map(|(k, &e)| (e, k)).collect();
        let mut cat_index: FxHashMap<Vec<u32>, usize> = FxHashMap::default();
        let (mut cats, mut edges, mut links) = (Vec::new(), Vec::new(), Vec::new());
        let mut link_index: FxHashMap<(usize, usize), usize> = FxHashMap::default();
        for &e in &order {
            let edge = &chart.edges[e];
            let qc: Vec<u32> = edge.qc().iter().map(|v| v.raw()).collect();
            let cat = *cat_index.entry(qc.clone()).or_insert_with(|| {
                cats.push(qc);
                cats.len() - 1
            });
            edges.push(ForestEdge {
                start: edge.start,
                end: edge.end,
                cat,
            });
            let m = index[&e];
            for &li in &kept[e] {
                link_index.insert((e, li), links.len());
                links.push((m, edge.links[li].map(|d| index[&(d as usize)])));
            }
        }
        let gold = gold_links.and_then(|gl| {
            gl.iter()
                .map(|&(e, li)| link_index.get(&(e as usize, li)).copied())
                .collect::<Option<Vec<usize>>>()
        });
        let roots = chart.roots.iter().map(|&r| index[&(r as usize)]).collect();
        Forest {
            edges,
            cats,
            links,
            roots,
            gold,
        }
    }

    /// The best derivation by `scores` (one per link) without the links in
    /// `banned`: the tree, its links (mothers before daughters) and its score.
    pub fn best(
        &self,
        pkg: &Package,
        scores: &[f64],
        banned: &[bool],
    ) -> Option<(Tree, Vec<usize>, f64)> {
        let (best, back) = self.inside(scores, banned);
        let root = *self
            .roots
            .iter()
            .filter(|&&r| best[r].is_finite())
            .max_by(|&&a, &&b| best[a].total_cmp(&best[b]))?;
        let mut links = Vec::new();
        let tree = self.tree(pkg, root, &back, &mut links);
        Some((tree, links, best[root]))
    }

    /// The best sequence of edges covering the sentence (`n` words) by the
    /// sum of their best derivations' scores, `penalty` subtracted for each
    /// one, without the links in `banned`; and the sum of their scores.
    pub fn best_fragments(
        &self,
        pkg: &Package,
        n: usize,
        scores: &[f64],
        banned: &[bool],
        penalty: f64,
    ) -> Option<(Vec<Fragment>, f64)> {
        let (best, back) = self.inside(scores, banned);
        // the best edge of each span
        let mut span: FxHashMap<(usize, usize), usize> = FxHashMap::default();
        for (e, edge) in self.edges.iter().enumerate() {
            if !best[e].is_finite() {
                continue;
            }
            let b = span.entry((edge.start, edge.end)).or_insert(e);
            if best[e] > best[*b] {
                *b = e;
            }
        }
        let mut ends: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n + 1];
        for (&(s, t), &e) in &span {
            ends[t].push((s, e));
        }
        // f[j]: the best cover of words 0..j, and its last edge
        let mut f = vec![(f64::NEG_INFINITY, usize::MAX); n + 1];
        f[0].0 = 0.0;
        for j in 1..=n {
            for &(s, e) in &ends[j] {
                let v = f[s].0 + best[e] - penalty;
                if v > f[j].0 {
                    f[j] = (v, e);
                }
            }
        }
        if !f[n].0.is_finite() {
            return None;
        }
        let mut fragments = Vec::new();
        let mut j = n;
        while j > 0 {
            let e = f[j].1;
            let mut links = Vec::new();
            let tree = self.tree(pkg, e, &back, &mut links);
            j = self.edges[e].start;
            fragments.push(Fragment {
                start: j,
                tree,
                links,
                score: best[e],
            });
        }
        fragments.reverse();
        let score = fragments.iter().map(|x| x.score).sum();
        Some((fragments, score))
    }

    /// The score of the best derivation of each edge and its link.
    fn inside(&self, scores: &[f64], banned: &[bool]) -> (Vec<f64>, Vec<usize>) {
        assert_eq!(scores.len(), self.links.len(), "one score per link");
        let mut best = vec![f64::NEG_INFINITY; self.edges.len()];
        let mut back = vec![usize::MAX; self.edges.len()];
        for (i, (m, l)) in self.links.iter().enumerate() {
            if banned[i] {
                continue;
            }
            let v = scores[i] + l.daughters().map(|d| best[d]).sum::<f64>();
            if v > best[*m] {
                best[*m] = v;
                back[*m] = i;
            }
        }
        (best, back)
    }

    fn tree(&self, pkg: &Package, e: usize, back: &[usize], links: &mut Vec<usize>) -> Tree {
        let i = back[e];
        links.push(i);
        let tree = self.links[i]
            .1
            .tree(pkg, |d| Some(self.tree(pkg, d, back, links)));
        tree.unwrap()
    }
}

/// The state of an edge in the depth-first walk of `visit`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    New,
    /// Its daughters are being visited: a link to it closes a cycle (or is
    /// part of a derivation that enters the cycle elsewhere: see the module).
    Open,
    Done,
}

fn visit(
    e: usize,
    chart: &Chart,
    first: &FxHashMap<EdgeId, usize>,
    state: &mut [Visit],
    order: &mut Vec<usize>,
    kept: &mut [Vec<usize>],
) {
    state[e] = Visit::Open;
    let links = &chart.edges[e].links;
    let mut idx: Vec<usize> = (0..links.len()).collect();
    if let Some(&g) = first.get(&(e as EdgeId)) {
        idx.retain(|&i| i != g);
        idx.insert(0, g);
    }
    for i in idx {
        let dtrs = links[i].map(|d| d as usize);
        if dtrs.daughters().any(|d| state[d] == Visit::Open) {
            continue;
        }
        for d in dtrs.daughters() {
            if state[d] == Visit::New {
                visit(d, chart, first, state, order, kept);
            }
        }
        kept[e].push(i);
    }
    state[e] = Visit::Done;
    order.push(e);
}
