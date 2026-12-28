//! Builds the semantics along given derivation trees (without parsing) and
//! compares the predicate-argument structures with given ones.
//!
//! Usage: cargo run --release -p enju-output --example semantics -- GRAMMAR_TOML TOKENS TREES PAS [OPTIONS]
//!   TOKENS, TREES, PAS  as written by tools/eval/so_to_input.py (see its documentation);
//!                       PAS `-` for no comparison
//!   --pas-out FILE      write the predicate-argument structures (the format of PAS; an empty
//!                       sentence where the semantics could not be built)
//!   --text FILE         the input text, one sentence per line (TOKENS has the offsets in it)
//!   --so FILE           write the results in the stand-off format (needs --text)
//!   --xml FILE          write the results in the XML format (needs --text)
//!   --templates FILE    the lexical templates, instead of those of GRAMMAR_TOML
//!   --quiet             print only the summary

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use enju_output::{Annotator, EnjuOutput, Pas, Text};
use hpsg_parser::{Package, Parser, Tree, Word};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quiet = args.iter().any(|a| a == "--quiet");
    let opt = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .map(|i| args[i + 1].clone())
    };
    let mut pkg = Package::load_with_templates(
        Path::new(&args[0]),
        opt("--templates").as_deref().map(Path::new),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let output = Arc::new(EnjuOutput::load(&mut pkg).unwrap_or_else(|e| panic!("{e}")));
    let pkg = Arc::new(pkg);
    let token_lines = blocks(&args[1]);
    let sentences: Vec<Vec<Word>> = token_lines.iter().map(|s| words(s)).collect();
    // Offsets of the words (columns 4 and 5), or those in the words joined with spaces.
    let spans: Vec<Vec<(usize, usize)>> = token_lines
        .iter()
        .map(|s| {
            let mut end = 0;
            s.iter()
                .map(|l| {
                    let f: Vec<&str> = l.split('\t').collect();
                    let span = match f.get(3..5) {
                        Some([a, b]) => (a.parse().unwrap(), b.parse().unwrap()),
                        _ => {
                            let start = if end == 0 { 0 } else { end + 1 };
                            (start, start + f[0].len())
                        }
                    };
                    end = span.1;
                    span
                })
                .collect()
        })
        .collect();
    let text: Option<Vec<String>> = opt("--text").map(|p| {
        let t: Vec<String> = std::fs::read_to_string(p)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(t.len(), sentences.len(), "--text: number of sentences");
        t
    });
    let (mut so, mut xml) = (String::new(), String::new());
    let mut annotator = Annotator::new(output.clone());
    let mut offset = 0;
    let trees: Vec<String> = std::fs::read_to_string(&args[2])
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    let gold = if args[3] == "-" {
        vec![Vec::new(); sentences.len()]
    } else {
        blocks(&args[3])
    };
    assert_eq!(sentences.len(), trees.len());
    assert_eq!(sentences.len(), gold.len());
    let mut pas_out = String::new();

    let mut parser = Parser::new(pkg);
    let (mut built, mut failed, mut no_tree) = (0, 0, 0);
    let (mut words, mut words_ok, mut gold_args, mut ok_args, mut our_args) = (0, 0, 0, 0, 0);
    let start = Instant::now();
    for (i, ws) in sentences.iter().enumerate() {
        let line = text.as_ref().map(|t| t[i].as_str()).unwrap_or("");
        let txt = Text {
            text: line,
            spans: &spans[i],
        };
        let sentence_offset = offset;
        offset += line.len() + 1;
        if trees[i] == "-" {
            no_tree += 1;
            pas_out.push('\n');
            let o = annotator.failure("no tree");
            o.write_so(&mut so, sentence_offset, &txt);
            o.write_xml(&mut xml, &txt);
            continue;
        }
        let tree = Tree::parse(&trees[i]).unwrap_or_else(|e| panic!("{}: {e}", trees[i]));
        parser.reset_store();
        let sem = match parser.semantics(ws, &tree) {
            Ok(s) => s,
            Err(e) => {
                failed += 1;
                pas_out.push('\n');
                if !quiet {
                    println!("{i}: semantics: {e}");
                }
                let o = annotator.failure(hpsg_parser::parse_status::SEMANTICS_ERROR);
                o.write_so(&mut so, sentence_offset, &txt);
                o.write_xml(&mut xml, &txt);
                continue;
            }
        };
        built += 1;
        if text.is_some() {
            let o = annotator
                .sentence(&mut parser, ws, &tree, &sem, None)
                .unwrap_or_else(|e| panic!("{e}"));
            if let (Some(reason), false) = (&o.reason, quiet) {
                println!("{i}: output: {reason}");
            }
            o.write_so(&mut so, sentence_offset, &txt);
            o.write_xml(&mut xml, &txt);
        }
        let rels = output.relations(&parser, &sem);
        for p in &rels.pas {
            pas_out += &pas_line(p.as_ref());
            pas_out.push('\n');
        }
        pas_out.push('\n');
        for (w, (p, g)) in rels.pas.iter().zip(&gold[i]).enumerate() {
            let ours = pas_line(p.as_ref());
            let o: Vec<&str> = ours.split('\t').collect();
            let gl: Vec<&str> = g.split('\t').collect();
            words += 1;
            words_ok += (o == gl) as usize;
            gold_args += gl.len() - 1;
            our_args += o.len() - 1;
            ok_args += gl[1..].iter().filter(|a| o[1..].contains(a)).count();
            if o != gl && !quiet {
                println!("{i}:{w}:{}: {ours} / enju {g}", ws[w].surface);
            }
        }
    }
    if let Some(p) = opt("--pas-out") {
        std::fs::write(p, &pas_out).unwrap();
    }
    if let Some(p) = opt("--so") {
        std::fs::write(p, &so).unwrap();
    }
    if let Some(p) = opt("--xml") {
        std::fs::write(p, &xml).unwrap();
    }
    println!(
        "semantics built for {built} trees ({failed} failed, {no_tree} without a tree) in {:.2?}",
        start.elapsed()
    );
    println!(
        "words with the same predicate and arguments: {words_ok}/{words}; \
         arguments: {ok_args} agree, {gold_args} given, {our_args} ours"
    );
}

/// The lines of each sentence of a file: every blank line ends one
/// (possibly empty) sentence.
fn blocks(path: &str) -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut out = vec![Vec::new()];
    for l in text.lines() {
        if l.is_empty() {
            out.push(Vec::new());
        } else {
            out.last_mut().unwrap().push(l.to_string());
        }
    }
    out.pop_if(|b| b.is_empty());
    out
}

/// The words of a sentence's lines `surface<TAB>base<TAB>pos...`: the base
/// form and POS tag of each word as its properties `base` and `pos` (those
/// of the Enju output).
fn words(lines: &[String]) -> Vec<Word> {
    lines
        .iter()
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            Word::new(f[0]).with("base", f[1]).with("pos", f[2])
        })
        .collect()
}

/// A word's predicate-argument structure in the format of
/// tools/eval/so_to_input.py (`-` for none).
fn pas_line(p: Option<&Pas>) -> String {
    p.map_or_else(|| "-".into(), |p| p.to_line())
}
