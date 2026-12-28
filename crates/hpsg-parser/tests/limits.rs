//! The limits of parsing with a grammar whose unary rule gives a new sign
//! each time it applies.

use std::sync::Arc;

use hpsg_parser::{Package, ParseOptions, Parser, Status};

fn package() -> Arc<Package> {
    let dir = std::env::temp_dir().join(format!("hpsg-parser-limits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write(
        "grammar.toml",
        "types = 'types.tfs'\ntemplates = 'templates.tfs'\nrules = 'grammar.tfs'\n\
         [parse]\nrestrict = ['DTR']\nquick_check = []\n\
         [semantics]\nlexical = 'sign'\ndaughters = ['DTR']\n",
    );
    write(
        "types.tfs",
        r"sign <- [bot] + [N\bot, DTR\bot].  succ <- [bot] + [PRED\bot].",
    );
    write("templates.tfs", "\"w\" := sign.\n");
    write(
        "grammar.tfs",
        r"unary_rule(grow, $D, $M) := $D = sign & N\$N, $M = sign & N\(succ & PRED\$N) & DTR\$D.",
    );
    let pkg = Package::load(&dir.join("grammar.toml")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::remove_dir_all(&dir).unwrap();
    Arc::new(pkg)
}

#[test]
fn unary_rules_without_end_stop_at_a_limit() {
    let pkg = package();
    let parse = |options: ParseOptions| {
        let mut parser = Parser::with_options(pkg.clone(), options).unwrap();
        let chart = parser.parse_lexical(&[&[0]]).unwrap();
        (chart.status, chart.edges.len())
    };
    let (status, edges) = parse(ParseOptions {
        max_edges: 100,
        ..ParseOptions::unlimited()
    });
    assert_eq!((status, edges), (Status::EdgeLimit, 101));
    let (status, _) = parse(ParseOptions {
        max_seconds: Some(0.05),
        ..ParseOptions::unlimited()
    });
    assert_eq!(status, Status::TimeLimit);
    let (status, _) = parse(ParseOptions {
        max_store_cells: pkg.store.len() + 10_000,
        ..ParseOptions::unlimited()
    });
    assert_eq!(status, Status::StoreLimit);
}
