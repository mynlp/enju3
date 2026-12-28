//! The derivations of a forest best first (n-best output,
//! [`Parser::nbest_semantics`](crate::Parser::nbest_semantics)).

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use rustc_hash::FxHashSet;

use crate::forest::Forest;
use crate::package::Package;
use crate::tree::Tree;

/// The derivations of a forest in the order of their scores, best first,
/// found lazily (Huang and Chiang 2005, "Better k-best parsing", algorithm 3).
pub struct KBest<'a> {
    forest: &'a Forest,
    scores: &'a [f64],
    /// Links into each edge; the node after the edges is a top node whose
    /// "links" are the roots.
    incoming: Vec<Vec<usize>>,
    /// The derivations of each node found so far, best first.
    found: Vec<Vec<Derivation>>,
    /// Candidates for the next derivation of each node (None before the first).
    candidates: Vec<Option<BinaryHeap<Derivation>>>,
    seen: Vec<FxHashSet<(usize, Vec<usize>)>>,
}

/// A derivation of a node: a link (for the top node an index of a root) and
/// the rank of the derivation of each daughter.
#[derive(Clone, Debug)]
struct Derivation {
    score: f64,
    link: usize,
    ranks: Vec<usize>,
}

impl PartialEq for Derivation {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Derivation {}
impl PartialOrd for Derivation {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Derivation {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score.total_cmp(&other.score)
    }
}

impl<'a> KBest<'a> {
    pub fn new(forest: &'a Forest, scores: &'a [f64]) -> Self {
        assert_eq!(scores.len(), forest.links.len(), "one score per link");
        let n = forest.edges.len();
        let mut incoming = vec![Vec::new(); n + 1];
        for (i, (m, _)) in forest.links.iter().enumerate() {
            incoming[*m].push(i);
        }
        incoming[n] = (0..forest.roots.len()).collect();
        KBest {
            forest,
            scores,
            incoming,
            found: vec![Vec::new(); n + 1],
            candidates: vec![None; n + 1],
            seen: vec![FxHashSet::default(); n + 1],
        }
    }

    /// The `k`-th best derivation of the forest (from 0): the tree, its links
    /// (mothers before daughters) and its score.
    pub fn get(&mut self, pkg: &Package, k: usize) -> Option<(Tree, Vec<usize>, f64)> {
        let top = self.forest.edges.len();
        let score = self.kth(top, k)?;
        let d = &self.found[top][k];
        let (root, rank) = (self.forest.roots[d.link], d.ranks[0]);
        let mut links = Vec::new();
        let tree = self.tree(pkg, root, rank, &mut links);
        Some((tree, links, score))
    }

    fn daughters(&self, v: usize, link: usize) -> Vec<usize> {
        if v == self.forest.edges.len() {
            vec![self.forest.roots[link]]
        } else {
            self.forest.links[link].1.daughters().collect()
        }
    }

    /// The score of a derivation of `v` by `link` with the daughters' ranks,
    /// if the daughters have them.
    fn score(&mut self, v: usize, link: usize, ranks: &[usize]) -> Option<f64> {
        let mut s = if v == self.forest.edges.len() {
            0.0
        } else {
            self.scores[link]
        };
        for (d, &r) in self.daughters(v, link).into_iter().zip(ranks) {
            s += self.kth(d, r)?;
        }
        Some(s)
    }

    /// The score of the `k`-th best derivation of node `v`, finding it.
    fn kth(&mut self, v: usize, k: usize) -> Option<f64> {
        if self.candidates[v].is_none() {
            let mut heap = BinaryHeap::new();
            for link in self.incoming[v].clone() {
                let ranks = vec![0; self.daughters(v, link).len()];
                if let Some(score) = self.score(v, link, &ranks) {
                    self.seen[v].insert((link, ranks.clone()));
                    heap.push(Derivation { score, link, ranks });
                }
            }
            self.candidates[v] = Some(heap);
        }
        while self.found[v].len() <= k {
            // the successors of the last derivation found
            if let Some(last) = self.found[v].last().cloned() {
                for j in 0..last.ranks.len() {
                    let mut ranks = last.ranks.clone();
                    ranks[j] += 1;
                    if !self.seen[v].insert((last.link, ranks.clone())) {
                        continue;
                    }
                    if let Some(score) = self.score(v, last.link, &ranks) {
                        let d = Derivation {
                            score,
                            link: last.link,
                            ranks,
                        };
                        self.candidates[v].as_mut().unwrap().push(d);
                    }
                }
            }
            let next = self.candidates[v].as_mut().unwrap().pop()?;
            self.found[v].push(next);
        }
        Some(self.found[v][k].score)
    }

    fn tree(&self, pkg: &Package, e: usize, k: usize, links: &mut Vec<usize>) -> Tree {
        let d = &self.found[e][k];
        links.push(d.link);
        let mut ranks = d.ranks.iter();
        let tree = (self.forest.links[d.link].1)
            .tree(pkg, |dtr| Some(self.tree(pkg, dtr, *ranks.next()?, links)));
        tree.unwrap()
    }
}
