//! The output of the Enju grammar on the test data of
//! grammars/english/testdata (made by enju3-devel from treebank trees written
//! for the tests, see its README): the semantics built along the gold
//! derivations must give the gold predicate-argument structures, and the
//! output (XML, stand-off, JSON and dependencies) must be the expected one
//! (`ENJU_UPDATE_EXPECTED=1 cargo test` rewrites it).

use std::path::Path;
use std::sync::Arc;

use enju_output::{Annotator, Arg, EnjuOutput, SentenceOutput, Text, failure_status};
use hpsg_parser::{Failure, Package, Parser, Status, Tree, Word};

fn testdata() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../grammars/english/testdata")
}

/// The grammar with the test data's templates, and its output.
fn package() -> (Arc<Package>, Arc<EnjuOutput>) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../grammars/english");
    let mut pkg = Package::load_with_templates(
        &dir.join("grammar.toml"),
        Some(&dir.join("testdata/templates.tfs")),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let output = EnjuOutput::load(&mut pkg).unwrap_or_else(|e| panic!("{e}"));
    (Arc::new(pkg), Arc::new(output))
}

fn read(name: &str) -> String {
    std::fs::read_to_string(testdata().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn words(sentence: &str) -> Vec<Word> {
    sentence
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            Word::new(f[0]).with("base", f[1]).with("pos", f[2])
        })
        .collect()
}

#[test]
fn gold_predicate_argument_structures() {
    let tokens = read("tokens.tsv");
    let trees = read("trees.txt");
    let pas = read("pas.txt");
    let (pkg, output) = package();
    let mut parser = Parser::new(pkg);
    for (i, ((sentence, tree), gold)) in tokens
        .split("\n\n")
        .zip(trees.lines())
        .zip(pas.split("\n\n"))
        .enumerate()
    {
        let ws = words(sentence);
        let sem = parser
            .semantics(&ws, &Tree::parse(tree).unwrap())
            .unwrap_or_else(|e| panic!("sentence {i}: {e}"));
        let rels = output.relations(&parser, &sem);
        for (w, (p, g)) in rels.pas.iter().zip(gold.lines()).enumerate() {
            let p = p
                .as_ref()
                .unwrap_or_else(|| panic!("sentence {i} word {w}: no predicate"));
            let mut ours = p.pred.clone();
            for (label, arg) in &p.args {
                match arg {
                    Arg::Word(a) => ours += &format!("\t{label}={a}"),
                    Arg::Unknown => ours += &format!("\t{label}=unk"),
                }
            }
            assert_eq!(ours, g, "sentence {i} word {w} ({})", ws[w].surface);
        }
    }
}

/// Compares `ours` with the expected output in the test data (or writes it
/// there with `ENJU_UPDATE_EXPECTED=1`).
fn expect(name: &str, ours: &str) {
    if std::env::var_os("ENJU_UPDATE_EXPECTED").is_some() {
        std::fs::write(testdata().join(name), ours).unwrap();
        return;
    }
    let expected = read(name);
    for (k, (o, e)) in ours.lines().zip(expected.lines()).enumerate() {
        assert_eq!(o, e, "{name} line {}", k + 1);
    }
    assert_eq!(
        ours.lines().count(),
        expected.lines().count(),
        "{name}: lines"
    );
}

#[test]
fn output() {
    let (pkg, output) = package();
    let (tokens, trees, text) = (read("tokens.tsv"), read("trees.txt"), read("sentences.txt"));
    let mut parser = Parser::new(pkg.clone());
    let mut annotator = Annotator::new(output.clone());
    let (mut so, mut xml, mut json, mut dep) =
        (String::new(), String::new(), String::new(), String::new());
    let mut offset = 0;
    for ((sentence, tree), line) in tokens.split("\n\n").zip(trees.lines()).zip(text.lines()) {
        let ws = words(sentence);
        let spans: Vec<(usize, usize)> = sentence
            .lines()
            .map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                (f[3].parse().unwrap(), f[4].parse().unwrap())
            })
            .collect();
        let tree = Tree::parse(tree).unwrap();
        let sem = parser.semantics(&ws, &tree).unwrap();
        let out = annotator
            .sentence(&mut parser, &ws, &tree, &sem, None)
            .unwrap();
        let txt = Text {
            text: line,
            spans: &spans,
        };
        out.write_so(&mut so, offset, &txt);
        out.write_xml(&mut xml, &txt);
        out.write_json(&mut json, &txt);
        out.write_dep(&mut dep, &output, &ws);
        offset += line.len() + 1;
    }
    expect("expected.so", &so);
    expect("expected.xml", &xml);
    expect("expected.json", &json);
    expect("expected.dep", &dep);
}

/// The XML of a sentence rebuilt from its JSON.
fn xml_of_json(json: &str) -> String {
    fn escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    }
    fn tag(name: &str, attrs: &serde_json::Value) -> String {
        let mut s = format!("<{name}");
        for (k, v) in attrs.as_object().unwrap() {
            s += &format!(" {k}=\"{}\"", escape(v.as_str().unwrap()));
        }
        s + ">"
    }
    /// `text[from..to]` (in characters) with the elements' tags.
    fn content(text: &[char], elements: &[serde_json::Value], from: usize, to: usize) -> String {
        let span = |e: &serde_json::Value, k: &str| e[k].as_u64().unwrap() as usize;
        let (mut s, mut pos) = (String::new(), from);
        for e in elements {
            s += &escape(&text[pos..span(e, "start")].iter().collect::<String>());
            let name = e["tag"].as_str().unwrap();
            s += &tag(name, &e["attrs"]);
            if name == "tok" {
                let word: String = text[span(e, "start")..span(e, "end")].iter().collect();
                assert_eq!(e["text"].as_str().unwrap(), word);
                s += &escape(&word);
            } else {
                let children = e["children"].as_array().unwrap();
                s += &content(text, children, span(e, "start"), span(e, "end"));
            }
            s += &format!("</{name}>");
            pos = span(e, "end");
        }
        s + &escape(&text[pos..to].iter().collect::<String>())
    }
    let v: serde_json::Value = serde_json::from_str(json).unwrap();
    let text: Vec<char> = v["text"].as_str().unwrap().chars().collect();
    let trees = v["trees"].as_array().unwrap();
    format!(
        "{}{}</sentence>\n",
        tag("sentence", &v["sentence"]),
        content(&text, trees, 0, text.len())
    )
}

#[test]
fn json_as_xml() {
    // the JSON carries the XML: the XML rebuilt from it is the XML, for the
    // parses, a failure, several trees (as fragments) and non-ASCII text
    let (pkg, output) = package();
    let (tokens, trees, text) = (read("tokens.tsv"), read("trees.txt"), read("sentences.txt"));
    let mut parser = Parser::new(pkg.clone());
    let mut annotator = Annotator::new(output.clone());
    let check = |out: &SentenceOutput, txt: &Text| {
        let (mut xml, mut json) = (String::new(), String::new());
        out.write_xml(&mut xml, txt);
        out.write_json(&mut json, txt);
        assert_eq!(json.lines().count(), 1);
        assert_eq!(xml_of_json(&json), xml);
    };
    for ((sentence, tree), line) in tokens.split("\n\n").zip(trees.lines()).zip(text.lines()) {
        let ws = words(sentence);
        let spans: Vec<(usize, usize)> = sentence
            .lines()
            .map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                (f[3].parse().unwrap(), f[4].parse().unwrap())
            })
            .collect();
        let tree = Tree::parse(tree).unwrap();
        let sem = parser.semantics(&ws, &tree).unwrap();
        let out = annotator
            .sentence(&mut parser, &ws, &tree, &sem, None)
            .unwrap();
        let txt = Text {
            text: line,
            spans: &spans,
        };
        check(&out, &txt);
        check(&annotator.failure("no successful parse"), &txt);
        let mut fragments = out.clone();
        fragments.trees = out.trees[0].children.clone();
        check(&fragments, &txt);
        let quoted = format!("«ä» {line} «»");
        let shift = "«ä» ".len();
        let shifted: Vec<(usize, usize)> =
            spans.iter().map(|&(s, t)| (s + shift, t + shift)).collect();
        check(
            &out,
            &Text {
                text: &quoted,
                spans: &shifted,
            },
        );
    }
}

#[test]
fn signs() {
    // the signs of the phrases: each phrase's DTRS are its daughters' signs
    let (pkg, output) = package();
    let (tokens, trees, text) = (read("tokens.tsv"), read("trees.txt"), read("sentences.txt"));
    let mut parser = Parser::new(pkg.clone());
    let mut annotator = Annotator::new(output.clone());
    let mut phrases = 0;
    for ((sentence, tree), line) in tokens.split("\n\n").zip(trees.lines()).zip(text.lines()) {
        let ws = words(sentence);
        let spans: Vec<(usize, usize)> = sentence
            .lines()
            .map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                (f[3].parse().unwrap(), f[4].parse().unwrap())
            })
            .collect();
        let tree = Tree::parse(tree).unwrap();
        let sem = parser.semantics(&ws, &tree).unwrap();
        let out = annotator
            .sentence(&mut parser, &ws, &tree, &sem, None)
            .unwrap();
        let mut json = String::new();
        let txt = Text {
            text: line,
            spans: &spans,
        };
        out.write_signs(&mut json, &parser.store, &txt);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let nodes = v["nodes"].as_array().unwrap();
        let feat = |n: &serde_json::Value, f: &str| -> Option<u64> {
            n["feats"]
                .as_array()?
                .iter()
                .find(|p| p[0] == f)
                .map(|p| p[1].as_u64().unwrap())
        };
        fn check(
            e: &serde_json::Value,
            nodes: &[serde_json::Value],
            feat: &dyn Fn(&serde_json::Value, &str) -> Option<u64>,
            phrases: &mut usize,
        ) {
            if e["tag"] == "tok" {
                assert!(e["text"].is_string());
                return;
            }
            let sign = &nodes[e["sign"].as_u64().unwrap() as usize];
            let kids: Vec<&serde_json::Value> = e["children"].as_array().unwrap().iter().collect();
            if kids[0]["tag"] == "cons" {
                *phrases += 1;
                let dtrs = &nodes[feat(sign, "DTRS").unwrap() as usize];
                let mut ours: Vec<u64> = (dtrs["feats"].as_array().unwrap().iter())
                    .map(|p| p[1].as_u64().unwrap())
                    .collect();
                let mut theirs: Vec<u64> =
                    kids.iter().map(|k| k["sign"].as_u64().unwrap()).collect();
                ours.sort();
                theirs.sort();
                assert_eq!(ours, theirs, "{}", e["attrs"]);
            }
            for k in kids {
                check(k, nodes, feat, phrases);
            }
        }
        for t in v["trees"].as_array().unwrap() {
            check(t, nodes, &feat, &mut phrases);
        }
    }
    assert!(phrases > 100);
}

#[test]
fn failures_have_their_status() {
    assert_eq!(
        failure_status(&Failure::Parse(Status::EdgeLimit)),
        "edge number limit exceeded"
    );
    let (_, output) = package();
    let mut annotator = Annotator::new(output);
    let out = annotator.failure(failure_status(&Failure::Parse(Status::NoParse)));
    assert_eq!(out.status, "no successful parse");
    assert!(out.trees.is_empty());
}
