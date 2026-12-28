//! Parsing with the Enju grammar on the test data of grammars/english/testdata
//! (made by enju3-devel from treebank trees written for the tests, see its
//! README): the gold derivations must be among those found, and the
//! semantics can be built along them.  Their output is tested in
//! `enju-output`.

use std::path::Path;
use std::sync::Arc;

use hpsg_parser::{
    AnalysisOptions, CellBeam, Chart, Failure, Forest, KBest, Link, Outcome, Package, ParseOptions,
    Parser, Status, Tree, Word, contains, count_trees,
};

fn testdata() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../grammars/english/testdata")
}

/// The grammar with the test data's templates.
fn package() -> Arc<Package> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../grammars/english");
    Arc::new(
        Package::load_with_templates(
            &dir.join("grammar.toml"),
            Some(&dir.join("testdata/templates.tfs")),
        )
        .unwrap_or_else(|e| panic!("{e}")),
    )
}

fn read(name: &str) -> String {
    std::fs::read_to_string(testdata().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn words(sentence: &str) -> Vec<Word> {
    sentence
        .lines()
        .map(|l| Word::new(l.split('\t').next().unwrap()))
        .collect()
}

/// The POS tags of a sentence of the test data (its third column), by which
/// the tests choose the candidate lexical entries.
fn pos_tags(sentence: &str) -> Vec<String> {
    sentence
        .lines()
        .map(|l| l.split('\t').nth(2).unwrap().to_string())
        .collect()
}

/// The template names at the leaves of a derivation, left to right.
fn leaves(t: &Tree, out: &mut Vec<String>) {
    match t {
        Tree::Lexical(name) => out.push(name.clone()),
        Tree::Rule(_, dtrs) => dtrs.iter().for_each(|d| leaves(d, out)),
    }
}

/// Lexical entries of each word (as a supertagger would give): the templates
/// of the gold derivations at all the words of the test data with the word's
/// POS tag.
fn candidates(pkg: &Package, tokens: &str, trees: &str) -> Vec<Vec<Vec<u32>>> {
    let mut by_pos: std::collections::BTreeMap<String, Vec<u32>> = Default::default();
    for (sentence, tree) in tokens.split("\n\n").zip(trees.lines()) {
        let mut names = Vec::new();
        leaves(&Tree::parse(tree).unwrap(), &mut names);
        for (pos, name) in pos_tags(sentence).into_iter().zip(names) {
            let ids = by_pos.entry(pos).or_default();
            let id = pkg.template_id(&name).unwrap();
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    tokens
        .split("\n\n")
        .map(|s| pos_tags(s).iter().map(|p| by_pos[p].clone()).collect())
        .collect()
}

fn parse(parser: &mut Parser, lexical: &[Vec<u32>]) -> hpsg_parser::Chart {
    let refs: Vec<&[u32]> = lexical.iter().map(Vec::as_slice).collect();
    parser.parse_lexical(&refs).unwrap()
}

#[test]
fn gold_derivations_are_found() {
    let pkg = package();
    let tokens = read("tokens.tsv");
    let trees = read("trees.txt");
    let lexical = candidates(&pkg, &tokens, &trees);
    let mut parser = Parser::new(pkg.clone());
    for (i, tree) in trees.lines().enumerate() {
        let chart = parse(&mut parser, &lexical[i]);
        assert_eq!(chart.status, Status::Success, "sentence {i}");
        assert!(count_trees(&chart) >= 1.0);
        let tree = Tree::parse(tree).unwrap();
        assert!(contains(&pkg, &chart, &tree), "sentence {i}: {tree}");
    }
}

#[test]
fn semantics_of_gold_derivations() {
    let pkg = package();
    let tokens = read("tokens.tsv");
    let trees = read("trees.txt");
    let mut parser = Parser::new(pkg);
    for (i, (sentence, tree)) in tokens.split("\n\n").zip(trees.lines()).enumerate() {
        let ws = words(sentence);
        let sem = parser
            .semantics(&ws, &Tree::parse(tree).unwrap())
            .unwrap_or_else(|e| panic!("sentence {i}: {e}"));
        assert_eq!(sem.words.len(), ws.len(), "sentence {i}");
        // each word's sign is found in the root by the paths of the daughters
        let mut ids: Vec<u32> = sem.words.iter().map(|&w| parser.store.id(w).0).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), ws.len(), "sentence {i}");
    }
}

#[test]
fn best_derivation_by_link_scores() {
    let pkg = package();
    let tokens = read("tokens.tsv");
    let trees = read("trees.txt");
    let lexical = candidates(&pkg, &tokens, &trees);
    let mut parser = Parser::new(pkg.clone());
    for (i, (sentence, tree)) in tokens.split("\n\n").zip(trees.lines()).take(3).enumerate() {
        let ws = words(sentence);
        let chart = parse(&mut parser, &lexical[i]);
        let tree = Tree::parse(tree).unwrap();
        let forest = Forest::new(&pkg, &chart, Some(&tree));
        let gold = forest
            .gold
            .clone()
            .expect("the gold derivation is in the forest");
        // the gold links score 1, the others 0: the best derivation is the gold one
        let mut scores = vec![0.0; forest.links.len()];
        for &i in &gold {
            scores[i] = 1.0;
        }
        let a = parser.best_semantics(&ws, &forest, &scores, 3).unwrap();
        assert_eq!(a.tree, tree);
        assert_eq!(a.score, gold.len() as f64);
        assert_eq!(a.retries, 0);
    }
}

#[test]
fn derivations_best_first() {
    let pkg = package();
    let tokens = read("tokens.tsv");
    let trees = read("trees.txt");
    let lexical = candidates(&pkg, &tokens, &trees);
    let mut parser = Parser::new(pkg.clone());
    for lex in lexical.iter().take(3) {
        let chart = parse(&mut parser, lex);
        let forest = Forest::new(&pkg, &chart, None);
        // arbitrary scores
        let scores: Vec<f64> = (0..forest.links.len())
            .map(|i| ((i * 7919) % 101) as f64 / 10.0)
            .collect();
        let best = forest
            .best(&pkg, &scores, &vec![false; scores.len()])
            .unwrap();
        let mut kbest = KBest::new(&forest, &scores);
        let n = count_trees(&chart).min(500.0) as usize;
        let mut seen = std::collections::HashSet::new();
        let mut prev = f64::INFINITY;
        for k in 0..n {
            let (tree, links, score) = kbest.get(&pkg, k).expect("as many as the trees");
            if k == 0 {
                assert_eq!(tree, best.0);
                assert!((score - best.2).abs() < 1e-6);
            }
            assert!(score <= prev + 1e-9);
            let sum: f64 = links.iter().map(|&i| scores[i]).sum();
            assert!((sum - score).abs() < 1e-6);
            assert!(seen.insert(tree.to_string()), "a derivation twice");
            prev = score;
        }
        if count_trees(&chart) <= 500.0 {
            assert!(kbest.get(&pkg, n).is_none());
        }
    }
}

#[test]
fn trees_round_trip() {
    let src = r#"(subj_head_schema (empty_spec_head_schema "[D<N.3sg>]") "[NP.nom<VP.bse>]-singular3rd_verb_rule")"#;
    let t = Tree::parse(src).unwrap();
    assert_eq!(t.to_string(), src);
    assert_eq!(t.len(), 2);
}

/// The supertagger's scores of a sentence for `parse_supertagged`: every
/// template is a label; log p 0 for the candidates of each word, `others` for
/// the rest.
fn tagger_scores(pkg: &Package, lexical: &[Vec<u32>], others: f32) -> (Vec<f32>, Vec<Option<u32>>) {
    let labels = pkg.template_names.len();
    let mut logp = vec![others; lexical.len() * labels];
    for (w, c) in lexical.iter().enumerate() {
        for &t in c {
            logp[w * labels + t as usize] = 0.0;
        }
    }
    (logp, (0..labels as u32).map(Some).collect())
}

const ANALYSIS: AnalysisOptions = AnalysisOptions {
    max_tries: 10,
    fragments: true,
    fragment_penalty: 2.0,
    nbest: 1,
};

#[test]
fn supertagged_sentences_are_parsed_with_wider_beams() {
    let pkg = package();
    let tokens = read("tokens.tsv");
    let lexical = candidates(&pkg, &tokens, &read("trees.txt"));
    let mut parser = Parser::new(pkg.clone());
    let labels = pkg.template_names.len();
    for (i, sentence) in tokens.split("\n\n").enumerate() {
        let words = words(sentence);
        // the candidates only with the wider beam: the first one leaves no entry
        let (logp, label_template) = tagger_scores(&pkg, &lexical[i], -100.0);
        let shifted: Vec<f32> = logp
            .iter()
            .map(|&x| if x == 0.0 { -5.0 } else { x })
            .collect();
        let p = parser
            .parse_supertagged(&shifted, labels, &label_template, &[0.1, 0.001], false)
            .unwrap();
        assert_eq!((p.status, p.widened), (Status::Success, 1), "sentence {i}");
        let forest = p.forest.unwrap();
        let scores = vec![0.0; forest.links.len()];
        let a = parser
            .analyze(&words, p.status, &forest, &scores, &ANALYSIS)
            .unwrap();
        match a.outcome {
            Outcome::Parsed(parses) => assert_eq!(parses.len(), 1, "sentence {i}"),
            _ => panic!("sentence {i}: not parsed"),
        }
        // the same beam twice is tried once
        let p = parser
            .parse_supertagged(&logp, labels, &label_template, &[0.1, 0.1], false)
            .unwrap();
        assert_eq!((p.status, p.widened), (Status::Success, 0), "sentence {i}");
    }
}

#[test]
fn sentences_cut_short_get_fragmental_parses() {
    let pkg = package();
    let tokens = read("tokens.tsv");
    let lexical = candidates(&pkg, &tokens, &read("trees.txt"));
    let labels = pkg.template_names.len();
    let (i, sentence) = (tokens.split("\n\n").enumerate())
        .max_by_key(|(_, s)| s.lines().count())
        .unwrap();
    // a limit of edges reached after the cells of single words
    let chart = parse(&mut Parser::new(pkg.clone()), &lexical[i]);
    let options = ParseOptions {
        max_edges: chart.edges.iter().filter(|e| e.end - e.start == 1).count(),
        ..ParseOptions::unlimited()
    };
    let mut parser = Parser::with_options(pkg.clone(), options).unwrap();
    let words = words(sentence);
    let (logp, label_template) = tagger_scores(&pkg, &lexical[i], -100.0);
    // a limit: no wider beam, and no forest without fragments
    let p = parser
        .parse_supertagged(&logp, labels, &label_template, &[0.1, 0.001], false)
        .unwrap();
    assert_eq!((p.status, p.widened), (Status::EdgeLimit, 0));
    assert!(p.forest.is_none());
    let p = parser
        .parse_supertagged(&logp, labels, &label_template, &[0.1], true)
        .unwrap();
    let forest = p.forest.unwrap();
    let scores = vec![0.0; forest.links.len()];
    let a = parser
        .analyze(&words, p.status, &forest, &scores, &ANALYSIS)
        .unwrap();
    assert!(matches!(a.outcome, Outcome::Fragmental(_)));
    let no_fragments = AnalysisOptions {
        fragments: false,
        ..ANALYSIS
    };
    let a = parser
        .analyze(&words, p.status, &forest, &scores, &no_fragments)
        .unwrap();
    assert!(matches!(
        a.outcome,
        Outcome::Failed(Failure::Parse(Status::EdgeLimit))
    ));
}

#[test]
fn errors_of_the_program_are_not_failures_of_sentences() {
    let pkg = package();
    let tokens = read("tokens.tsv");
    let lexical = candidates(&pkg, &tokens, &read("trees.txt"));
    let mut parser = Parser::new(pkg.clone());
    let sentence = tokens.split("\n\n").next().unwrap();
    let words = words(sentence);
    let chart = parse(&mut parser, &lexical[0]);
    let forest = Forest::of_chart(&pkg, &chart, false).unwrap();
    let scores = vec![0.0; forest.links.len()];
    // words that are not those of the forest: an error, not a semantics error
    let e = parser
        .analyze(&words[1..], chart.status, &forest, &scores, &ANALYSIS)
        .err()
        .unwrap();
    assert!(!e.is_derivation_failure(), "{e}");
}

/// The longest sentence of the test data and the candidates of its words.
fn longest_sentence(pkg: &Package) -> Vec<Vec<u32>> {
    let tokens = read("tokens.tsv");
    let lexical = candidates(pkg, &tokens, &read("trees.txt"));
    lexical.into_iter().max_by_key(|l| l.len()).unwrap()
}

#[test]
fn limits_stop_parsing_with_their_status() {
    let pkg = package();
    let lexical = longest_sentence(&pkg);
    let n = lexical.len();
    let full = parse(&mut Parser::new(pkg.clone()), &lexical);
    assert_eq!(full.status, Status::Success);
    let with = |options: ParseOptions| {
        parse(
            &mut Parser::with_options(pkg.clone(), options).unwrap(),
            &lexical,
        )
    };
    let unlimited = ParseOptions::unlimited;
    let stopped = |options: ParseOptions, status: Status| {
        let chart = with(options);
        assert_eq!(chart.status, status);
        assert!(chart.roots.is_empty(), "{status:?}");
    };
    stopped(
        ParseOptions {
            max_sentence_length: n - 1,
            ..unlimited()
        },
        Status::TooLong,
    );
    stopped(
        ParseOptions {
            max_edges: full.edges.len() - 1,
            ..unlimited()
        },
        Status::EdgeLimit,
    );
    stopped(
        ParseOptions {
            max_store_cells: pkg.store.len() + 1,
            ..unlimited()
        },
        Status::StoreLimit,
    );
    stopped(
        ParseOptions {
            max_seconds: Some(1e-9),
            ..unlimited()
        },
        Status::TimeLimit,
    );
    let mut unknown = lexical.clone();
    unknown[2].clear();
    let chart = parse(&mut Parser::new(pkg.clone()), &unknown);
    assert_eq!(chart.status, Status::UnknownWord(2));
    let chart = parse(&mut Parser::new(pkg.clone()), &[]);
    assert_eq!(chart.status, Status::Empty);
    // at the limits: the full chart
    for options in [
        ParseOptions {
            max_sentence_length: n,
            ..unlimited()
        },
        ParseOptions {
            max_edges: full.edges.len(),
            ..unlimited()
        },
        ParseOptions {
            max_constituent_length: Some(n),
            ..unlimited()
        },
    ] {
        let chart = with(options);
        assert_eq!(
            (chart.status, chart.edges.len()),
            (Status::Success, full.edges.len())
        );
    }
    // a phrase inside the sentence has at most max_constituent_length words
    let chart = with(ParseOptions {
        max_constituent_length: Some(2),
        ..unlimited()
    });
    assert!(chart.edges.len() < full.edges.len());
    assert!(
        chart
            .edges
            .iter()
            .all(|e| e.start == 0 || e.end == n || e.end - e.start <= 2)
    );
}

#[test]
fn the_cell_beam_keeps_the_best_edges_of_each_cell() {
    let pkg = package();
    let lexical = longest_sentence(&pkg);
    let n = lexical.len();
    // the candidates of a word scored 0, -0.7, -1.4, ...
    let scores: Vec<Vec<f32>> = lexical
        .iter()
        .map(|c| (0..c.len()).map(|k| -0.7 * k as f32).collect())
        .collect();
    let lex: Vec<&[u32]> = lexical.iter().map(Vec::as_slice).collect();
    let sc: Vec<&[f32]> = scores.iter().map(Vec::as_slice).collect();
    let parse_with = |beam: CellBeam, scored: bool| {
        let options = ParseOptions {
            cell_beam: beam,
            ..ParseOptions::unlimited()
        };
        let mut parser = Parser::with_options(pkg.clone(), options).unwrap();
        parser
            .parse_scored(&lex, scored.then_some(&sc[..]))
            .unwrap()
    };
    let all = parse_with(CellBeam::default(), true);
    // a beam that keeps everything: the inside scores of the edges
    let wide = parse_with(
        CellBeam {
            width: Some(1e9),
            edges: None,
        },
        true,
    );
    assert_eq!(wide.kept_edges().len(), all.edges.len());
    for e in &wide.edges {
        let expected = e
            .links
            .iter()
            .map(|l| match *l {
                Link::Lexical { template } => {
                    let k = lexical[e.start]
                        .iter()
                        .position(|&t| t == template)
                        .unwrap();
                    scores[e.start][k]
                }
                Link::Unary { dtr, .. } => wide.edges[dtr as usize].score,
                Link::Binary { left, right, .. } => {
                    wide.edges[left as usize].score + wide.edges[right as usize].score
                }
            })
            .fold(f32::NEG_INFINITY, f32::max);
        assert_eq!(e.score, expected);
    }
    // the edges built in a cell and those it keeps
    let check = |chart: &Chart, keep: &dyn Fn(&[f32], f32) -> bool| {
        for i in 0..n {
            for j in i + 1..=n {
                let built: Vec<f32> = (chart.edges.iter())
                    .filter(|e| (e.start, e.end) == (i, j))
                    .map(|e| e.score)
                    .collect();
                let kept = chart.cell(i, j);
                if j - i == 1 || j - i == n {
                    // words and the whole sentence: all
                    assert_eq!(kept.len(), built.len(), "{i}..{j}");
                } else {
                    let expected = built.iter().filter(|&&s| keep(&built, s)).count();
                    assert_eq!(kept.len(), expected, "{i}..{j}");
                    assert!(
                        kept.iter()
                            .all(|&e| keep(&built, chart.edges[e as usize].score))
                    );
                }
            }
        }
    };
    let best = |b: &[f32]| b.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let narrow = parse_with(
        CellBeam {
            width: Some(1.0),
            edges: None,
        },
        true,
    );
    assert!(narrow.edges.len() < all.edges.len());
    check(&narrow, &|b, s| s >= best(b) - 1.0);
    let two = parse_with(
        CellBeam {
            width: None,
            edges: Some(2),
        },
        true,
    );
    check(&two, &|b, s| {
        let mut sorted = b.to_vec();
        sorted.sort_by(|x, y| y.total_cmp(x));
        sorted.len() < 2 || s >= sorted[1]
    });
    // without scores there is no beam
    let unscored = parse_with(
        CellBeam {
            width: Some(1.0),
            edges: Some(2),
        },
        false,
    );
    assert_eq!(unscored.edges.len(), all.edges.len());
}

#[test]
fn daughters_must_be_at_the_given_paths() {
    // only the head daughters' path: the non-head daughters are at none
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../grammars/english");
    let text = std::fs::read_to_string(dir.join("grammar.toml")).unwrap();
    let paths = r"daughters = ['DTRS\HEAD_DTR', 'DTRS\NONHEAD_DTR']";
    assert!(text.contains(paths));
    let text = text
        .replace(paths, r"daughters = ['DTRS\HEAD_DTR']")
        .replace("types = \"", &format!("types = \"{}/", dir.display()))
        .replace("rules = \"", &format!("rules = \"{}/", dir.display()));
    let tmp = std::env::temp_dir().join(format!("hpsg-parser-test-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let config = tmp.join("grammar.toml");
    std::fs::write(&config, text).unwrap();
    let e = Package::load(&config).err().expect("an error");
    std::fs::remove_dir_all(&tmp).unwrap();
    assert!(
        e.message
            .contains("is at none of the paths of semantics.daughters"),
        "{e}"
    );
}
