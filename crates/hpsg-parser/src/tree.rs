//! Derivation trees in a packed chart.
//!
//! Trees are written as `(rule child ...)` with lexical entries as quoted
//! template names, e.g. `(subj_head_schema "[<NP.3sg>]" "[NP.nom<V.bse>]")`.

use rustc_hash::FxHashMap;

use crate::chart::{Chart, EdgeId, Link};
use crate::package::Package;

/// A derivation tree with rule and template names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tree {
    Lexical(String),
    Rule(String, Vec<Tree>),
}

impl Tree {
    /// Number of words.
    pub fn len(&self) -> usize {
        match self {
            Tree::Lexical(_) => 1,
            Tree::Rule(_, ts) => ts.iter().map(Tree::len).sum(),
        }
    }

    /// Always false: a tree has at least one word.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The template names of the words, left to right.
    pub fn leaves(&self) -> Vec<&str> {
        fn walk<'a>(t: &'a Tree, out: &mut Vec<&'a str>) {
            match t {
                Tree::Lexical(name) => out.push(name),
                Tree::Rule(_, ts) => ts.iter().for_each(|t| walk(t, out)),
            }
        }
        let mut out = Vec::new();
        walk(self, &mut out);
        out
    }

    pub fn parse(src: &str) -> Result<Tree, String> {
        let mut toks = tokenize(src)?.into_iter().peekable();
        let t = parse_tree(&mut toks)?;
        if toks.next().is_some() {
            return Err("trailing input after the tree".into());
        }
        Ok(t)
    }
}

impl std::fmt::Display for Tree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // quoted with `\` and `"` escaped, as `Tree::parse` reads it
            Tree::Lexical(t) => write!(f, "\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\"")),
            Tree::Rule(r, ts) => {
                write!(f, "({r}")?;
                for t in ts {
                    write!(f, " {t}")?;
                }
                write!(f, ")")
            }
        }
    }
}

enum Tok {
    Open,
    Close,
    Atom(String),
    Str(String),
}

fn tokenize(src: &str) -> Result<Vec<Tok>, String> {
    let mut out = Vec::new();
    let mut chars = src.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            c if c.is_whitespace() => {
                chars.next();
            }
            '(' => {
                chars.next();
                out.push(Tok::Open);
            }
            ')' => {
                chars.next();
                out.push(Tok::Close);
            }
            '"' => {
                chars.next();
                let mut s = String::new();
                loop {
                    match chars.next() {
                        None => return Err("unterminated string".into()),
                        Some('"') => break,
                        Some('\\') => s.push(chars.next().ok_or("unterminated string")?),
                        Some(c) => s.push(c),
                    }
                }
                out.push(Tok::Str(s));
            }
            _ => {
                let mut s = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() || c == '(' || c == ')' || c == '"' {
                        break;
                    }
                    s.push(c);
                    chars.next();
                }
                out.push(Tok::Atom(s));
            }
        }
    }
    Ok(out)
}

fn parse_tree(toks: &mut std::iter::Peekable<std::vec::IntoIter<Tok>>) -> Result<Tree, String> {
    match toks.next() {
        Some(Tok::Str(s)) => Ok(Tree::Lexical(s)),
        Some(Tok::Open) => {
            let Some(Tok::Atom(rule)) = toks.next() else {
                return Err("expected a rule name".into());
            };
            let mut kids = Vec::new();
            while !matches!(toks.peek(), Some(Tok::Close) | None) {
                kids.push(parse_tree(toks)?);
            }
            toks.next().ok_or("unbalanced parentheses")?;
            Ok(Tree::Rule(rule, kids))
        }
        _ => Err("expected a tree".into()),
    }
}

/// Number of derivation trees of each root edge (as a float: it can be
/// huge).  Cyclic derivations (unary chains back to the same edge) are not
/// counted (with unary cycles in the chart, the count of an edge inside one
/// depends on where the cycle is entered).
pub fn count_trees(chart: &Chart) -> f64 {
    let mut memo = FxHashMap::default();
    chart
        .roots
        .iter()
        .map(|&e| count(chart, e, &mut memo))
        .sum()
}

fn count(chart: &Chart, e: EdgeId, memo: &mut FxHashMap<EdgeId, Option<f64>>) -> f64 {
    match memo.get(&e) {
        Some(Some(n)) => return *n,
        Some(None) => return 0.0, // on the current path: a cycle
        None => {}
    }
    memo.insert(e, None);
    let n = chart.edges[e as usize]
        .links
        .iter()
        .map(|l| match *l {
            Link::Lexical { .. } => 1.0,
            Link::Unary { dtr, .. } => count(chart, dtr, memo),
            Link::Binary { left, right, .. } => {
                count(chart, left, memo) * count(chart, right, memo)
            }
        })
        .sum();
    memo.insert(e, Some(n));
    n
}

/// Some derivation of an edge (the first non-cyclic link at each node).
pub fn some_tree(pkg: &Package, chart: &Chart, e: EdgeId) -> Tree {
    fn go(pkg: &Package, chart: &Chart, e: EdgeId, path: &mut Vec<EdgeId>) -> Option<Tree> {
        if path.contains(&e) {
            return None;
        }
        path.push(e);
        let t = (chart.edges[e as usize].links.iter())
            .find_map(|l| l.tree(pkg, |d| go(pkg, chart, d, path)));
        path.pop();
        t
    }
    go(pkg, chart, e, &mut Vec::new()).expect("every edge has a non-cyclic derivation")
}

/// True if the tree is one of the derivations of a root edge.
pub fn contains(pkg: &Package, chart: &Chart, tree: &Tree) -> bool {
    if tree.len() != chart.n {
        return false;
    }
    let mut memo = FxHashMap::default();
    chart
        .roots
        .iter()
        .any(|&e| matches(pkg, chart, e, tree, &mut memo))
}

fn matches(
    pkg: &Package,
    chart: &Chart,
    e: EdgeId,
    tree: &Tree,
    memo: &mut FxHashMap<(EdgeId, *const Tree), bool>,
) -> bool {
    let key = (e, tree as *const Tree);
    if let Some(&m) = memo.get(&key) {
        return m;
    }
    memo.insert(key, false);
    let rules = pkg.grammar.rules();
    let m = chart.edges[e as usize]
        .links
        .iter()
        .any(|l| match (*l, tree) {
            (Link::Lexical { template }, Tree::Lexical(name)) => {
                &pkg.template_names[template as usize] == name
            }
            (Link::Unary { rule, dtr }, Tree::Rule(name, kids)) => {
                kids.len() == 1
                    && &rules[rule as usize].name == name
                    && matches(pkg, chart, dtr, &kids[0], memo)
            }
            (Link::Binary { rule, left, right }, Tree::Rule(name, kids)) => {
                kids.len() == 2
                    && &rules[rule as usize].name == name
                    && matches(pkg, chart, left, &kids[0], memo)
                    && matches(pkg, chart, right, &kids[1], memo)
            }
            _ => false,
        });
    memo.insert(key, m);
    m
}

/// The links of `tree` in the chart, as (edge, index of the link in the
/// edge), mothers before daughters; `None` if it is not a derivation.
pub fn derivation(pkg: &Package, chart: &Chart, tree: &Tree) -> Option<Vec<(EdgeId, usize)>> {
    if tree.len() != chart.n {
        return None;
    }
    let mut memo = FxHashMap::default();
    let root = *chart
        .roots
        .iter()
        .find(|&&e| matches(pkg, chart, e, tree, &mut memo))?;
    let mut out = Vec::new();
    collect(pkg, chart, root, tree, &mut memo, &mut out);
    Some(out)
}

fn collect(
    pkg: &Package,
    chart: &Chart,
    e: EdgeId,
    tree: &Tree,
    memo: &mut FxHashMap<(EdgeId, *const Tree), bool>,
    out: &mut Vec<(EdgeId, usize)>,
) {
    let rules = pkg.grammar.rules();
    for (i, l) in chart.edges[e as usize].links.iter().enumerate() {
        match (*l, tree) {
            (Link::Lexical { template }, Tree::Lexical(name))
                if &pkg.template_names[template as usize] == name =>
            {
                out.push((e, i));
                return;
            }
            (Link::Unary { rule, dtr }, Tree::Rule(name, kids))
                if kids.len() == 1
                    && &rules[rule as usize].name == name
                    && matches(pkg, chart, dtr, &kids[0], memo) =>
            {
                out.push((e, i));
                collect(pkg, chart, dtr, &kids[0], memo, out);
                return;
            }
            (Link::Binary { rule, left, right }, Tree::Rule(name, kids))
                if kids.len() == 2
                    && &rules[rule as usize].name == name
                    && matches(pkg, chart, left, &kids[0], memo)
                    && matches(pkg, chart, right, &kids[1], memo) =>
            {
                out.push((e, i));
                collect(pkg, chart, left, &kids[0], memo, out);
                collect(pkg, chart, right, &kids[1], memo, out);
                return;
            }
            _ => {}
        }
    }
    unreachable!("collect is called on matching edges only");
}

#[cfg(test)]
mod tests {
    use super::Tree;

    #[test]
    fn written_trees_are_read_back() {
        for name in ["N", "名詞", "a\tb", "e\u{301}", r#"q"u\o\"te"#, "(x)", ""] {
            let t = Tree::Rule("r".into(), vec![Tree::Lexical(name.into())]);
            let back = Tree::parse(&t.to_string()).unwrap();
            assert_eq!(back.to_string(), t.to_string());
            assert!(matches!(&back, Tree::Rule(_, ts) if matches!(&ts[0], Tree::Lexical(n) if n == name)));
        }
    }
}
