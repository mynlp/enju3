//! The next best derivation when a rule application fails with the full
//! signs: a small grammar whose rule `r` needs a feature of its left
//! daughter that parsing does not see.

use std::sync::{Arc, OnceLock};

use hpsg_parser::{Forest, ForestLink, NoSemantics, Package, Parser, SemError, Tree, Word};

fn package() -> Arc<Package> {
    static PACKAGE: OnceLock<Arc<Package>> = OnceLock::new();
    PACKAGE.get_or_init(load).clone()
}

fn load() -> Arc<Package> {
    let dir = std::env::temp_dir().join(format!("hpsg-parser-retries-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write(
        "grammar.toml",
        "types = 'types.tfs'\ntemplates = 'templates.tfs'\nrules = 'grammar.tfs'\n\
         [parse]\nrestrict = ['SEM', 'DTRS']\nquick_check = ['CAT']\n\
         [semantics]\nlexical = 'sign'\ndaughters = ['DTRS\\L', 'DTRS\\R']\n",
    );
    write(
        "types.tfs",
        r"cat <- [bot].  a <- [cat].  a1 <- [a].  a2 <- [a].  b <- [cat].  ab <- [cat].
          c <- [cat].  s <- [cat].
          sem <- [bot].  x <- [sem].  y <- [sem].
          dtrs <- [bot] + [L\sign, R\sign].
          sign <- [bot] + [CAT\cat, SEM\sem, DTRS\dtrs].",
    );
    write(
        "templates.tfs",
        "\"A1\" := sign & CAT\\a1 & SEM\\x.\n\"A2\" := sign & CAT\\a2 & SEM\\y.\n\
         \"B\" := sign & CAT\\b.\n\"C\" := sign & CAT\\c.\n",
    );
    write(
        "grammar.tfs",
        r"binary_rule(r, $L, $R, $M) :=
              $L = CAT\a & SEM\x, $R = CAT\b, $M = CAT\ab & DTRS\(L\$L & R\$R).
          binary_rule(left, $L, $R, $M) :=
              $L = CAT\ab, $R = CAT\c, $M = CAT\s & DTRS\(L\$L & R\$R).
          binary_rule(right, $L, $R, $M) :=
              $L = CAT\c, $R = CAT\ab, $M = CAT\s & DTRS\(L\$L & R\$R).
          root($S) := $S = CAT\s.",
    );
    let pkg = Package::load(&dir.join("grammar.toml")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::remove_dir_all(&dir).unwrap();
    Arc::new(pkg)
}

/// The forest of the sentence of `templates` (the alternatives of each
/// word), and scores that prefer the entry A2, with which `r` fails.
fn forest(pkg: &Arc<Package>, parser: &mut Parser, templates: &[&[&str]]) -> (Forest, Vec<f64>) {
    let ids: Vec<Vec<u32>> = templates
        .iter()
        .map(|ts| ts.iter().map(|t| pkg.template_id(t).unwrap()).collect())
        .collect();
    let lexical: Vec<&[u32]> = ids.iter().map(|v| v.as_slice()).collect();
    let chart = parser.parse_lexical(&lexical).unwrap();
    let forest = Forest::whole(pkg, &chart);
    let a2 = pkg.template_id("A2").unwrap();
    let scores = (forest.links.iter())
        .map(|&(_, l)| match l {
            ForestLink::Lexical { template } if template == a2 => 1.0,
            _ => 0.0,
        })
        .collect();
    (forest, scores)
}

fn words(n: usize) -> Vec<Word> {
    (0..n).map(|i| Word::new(format!("w{i}"))).collect()
}

#[test]
fn the_failing_rule_application_is_dropped() {
    let pkg = package();
    let mut parser = Parser::new(pkg.clone());
    // the failing application before and after a word of the derivation
    for (templates, tree) in [
        (
            [&["A2", "A1"][..], &["B"], &["C"]],
            r#"(left (r "A1" "B") "C")"#,
        ),
        (
            [&["C"][..], &["A2", "A1"], &["B"]],
            r#"(right "C" (r "A1" "B"))"#,
        ),
    ] {
        let (forest, scores) = forest(&pkg, &mut parser, &templates);
        let words = words(3);
        let a = parser
            .best_semantics(&words, &forest, &scores, 3)
            .unwrap_or_else(|_| panic!("no analysis: {tree}"));
        assert_eq!((&a.tree, a.retries, a.score), (&Tree::parse(tree).unwrap(), 1, 0.0));
        // the n-best list skips the failing derivation
        let n = parser.nbest_semantics(&words, &forest, &scores, 2, 3).unwrap();
        assert_eq!(n.len(), 1);
        assert_eq!((&n[0].tree, n[0].retries), (&a.tree, 1));
        // one try only: the failure of the best derivation
        match parser.best_semantics(&words, &forest, &scores, 1) {
            Err(NoSemantics::Failed(SemError::RuleFailed { rule, start, end, .. }, 1)) => {
                let at = if tree.starts_with("(left") { (0, 2) } else { (1, 3) };
                assert_eq!((rule.as_str(), (start, end)), ("r", at));
            }
            _ => panic!("not the failure of r: {tree}"),
        }
    }
}

#[test]
fn fragments_without_the_failing_rule_application() {
    let pkg = package();
    let mut parser = Parser::new(pkg.clone());
    // no parse: the best fragments are B and (r A2 B), which fails, then (r A1 B)
    let (forest, scores) = forest(&pkg, &mut parser, &[&["B"], &["A2", "A1"], &["B"]]);
    let words = words(3);
    let f = parser
        .best_fragments(&words, &forest, &scores, 2.0, 3)
        .unwrap_or_else(|_| panic!("no fragments"));
    let trees: Vec<(usize, String)> = (f.fragments.iter())
        .map(|(f, _)| (f.start, f.tree.to_string()))
        .collect();
    let expected = [(0, "\"B\""), (1, "(r \"A1\" \"B\")")];
    assert_eq!(trees.len(), 2, "{trees:?}");
    for ((start, tree), (s, t)) in trees.iter().zip(expected) {
        assert_eq!((*start, tree.as_str()), (s, t));
    }
    assert_eq!(f.retries, 1);
    assert_eq!((f.fragments[1].1.start, f.score), (1, 0.0));
}
