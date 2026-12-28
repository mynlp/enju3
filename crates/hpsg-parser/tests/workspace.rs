//! Lexical templates copied into a feature structure workspace and back,
//! and rules applied to workspace nodes.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hpsg_grammar::{ApplyError, Grammar, resume};
use hpsg_parser::{Package, Parser, Tree, Word};
use tfs_core::{Atom, Handle, Store, TypeId, Workspace};
use tfs_text::workspace::{node_from_desc, node_to_string};
use tfs_text::{fs_to_string, parse_path};

#[test]
fn templates_round_trip() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../grammars/english");
    let pkg = Package::load_with_templates(
        &dir.join("grammar.toml"),
        Some(&dir.join("testdata/templates.tfs")),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let mut ws = Workspace::new(pkg.ts.clone());
    let mut out = Store::new(pkg.ts.clone());
    for (id, name) in pkg.template_names.iter().enumerate().step_by(5) {
        let fs = pkg.template(id as u32);
        let h = ws.import(&pkg.store, fs).unwrap();
        let c = ws.copy(h).unwrap();
        assert!(ws.equivalent(h, c).unwrap(), "{name}");
        let back = ws.export(c, &mut out).unwrap();
        assert!(pkg.store.equivalent_in(fs, &out, back), "{name}");
        assert_eq!(
            fs_to_string(&out, back),
            tfs_text::workspace::node_to_string(&mut ws, h).unwrap(),
            "{name}"
        );
    }
    // Two copies of a template are independent.
    let id = pkg
        .template_names
        .iter()
        .position(|n| n.contains("verb"))
        .unwrap() as u32;
    let a = ws.import(&pkg.store, pkg.template(id)).unwrap();
    let b = ws.import(&pkg.store, pkg.template(id)).unwrap();
    let head = parse_path(&pkg.ts, r"SYNSEM\LOCAL\CAT\HEAD").unwrap();
    let ha = ws.get(a, &head).unwrap().unwrap();
    let hb = ws.get(b, &head).unwrap().unwrap();
    assert!(!ws.identical(ha, hb).unwrap());
    assert!(ws.equivalent(a, b).unwrap());
    assert!(ws.restrict(a, &head).unwrap());
    assert!(!ws.equivalent(a, b).unwrap());
}

// ---- rules applied to workspace nodes ----

fn words(sentence: &str) -> Vec<Word> {
    sentence
        .lines()
        .map(|l| Word::new(l.split('\t').next().unwrap()))
        .collect()
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The `[semantics] lexical` description of grammar.toml.
fn lexical_description(dir: &Path) -> String {
    let text = std::fs::read_to_string(dir.join("grammar.toml")).unwrap();
    let v: toml::Value = toml::from_str(&text).unwrap();
    v["semantics"]["lexical"].as_str().unwrap().to_string()
}

struct Env {
    dir: PathBuf,
    pkg: Arc<Package>,
    lexical: String,
}

impl Env {
    fn new() -> Env {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../grammars/english");
        let pkg = Arc::new(
            Package::load_with_templates(
                &dir.join("grammar.toml"),
                Some(&dir.join("testdata/templates.tfs")),
            )
            .unwrap_or_else(|e| panic!("{e}")),
        );
        let lexical = lexical_description(&dir);
        Env { dir, pkg, lexical }
    }

    /// Unifies a leaf with a template and the word's information, as the
    /// parser does when building semantics.
    fn leaf(&self, ws: &mut Workspace, h: Handle, template: &str, w: &Word, i: usize) -> bool {
        let Some(id) = self.pkg.template_id(template) else {
            panic!("unknown template {template}");
        };
        let t = ws.import(&self.pkg.store, self.pkg.template(id)).unwrap();
        let src = self
            .lexical
            .replace("{surface}", &quote(&w.surface))
            .replace("{template}", &quote(template))
            .replace("{position}", &i.to_string());
        let Some(lex) = node_from_desc(ws, &src, &[]).unwrap() else {
            return false;
        };
        ws.unify(h, t).unwrap() && ws.unify(h, lex).unwrap()
    }

    /// Builds the signs of `tree` top-down on `h` with `rules`.
    fn build(
        &self,
        ws: &mut Workspace,
        (store, grammar): (&Store, &Grammar),
        h: Handle,
        tree: &Tree,
        words: &[Word],
        pos: &mut usize,
    ) -> bool {
        match tree {
            Tree::Lexical(t) => {
                *pos += 1;
                self.leaf(ws, h, t, &words[*pos - 1], *pos - 1)
            }
            Tree::Rule(name, dtrs) => {
                let hs: Vec<Handle> = dtrs.iter().map(|_| ws.new_node(TypeId::BOT)).collect();
                if !grammar.ws_apply_rule(store, ws, name, h, &hs, 0).unwrap() {
                    return false;
                }
                dtrs.iter()
                    .zip(&hs)
                    .all(|(d, &dh)| self.build(ws, (store, grammar), dh, d, words, pos))
            }
        }
    }

    fn grammar(&self) -> (&Store, &Grammar) {
        (&self.pkg.store, &self.pkg.grammar)
    }
}

const JOHN_RUNS: &str = r#"(subj_head_schema (empty_spec_head_schema "[D<N.3sg>]") "[NP.nom<VP.bse>]-singular3rd_verb_rule")"#;

#[test]
fn trees_with_the_wrong_number_of_daughters_are_errors() {
    let env = Env::new();
    let mut parser = Parser::new(env.pkg.clone());
    let (john, runs) = ("John\tjohn\tNNP\n", "runs\trun\tVBZ\n");
    let verb = r#""[NP.nom<VP.bse>]-singular3rd_verb_rule""#;
    for (sentence, tree) in [
        // a unary rule with two daughters (under a binary one with one)
        (
            format!("{john}{runs}"),
            format!(r#"(subj_head_schema (empty_spec_head_schema "[D<N.3sg>]" {verb}))"#),
        ),
        // a binary rule with three daughters
        (
            format!("{john}{runs}{runs}"),
            format!(r#"(subj_head_schema (empty_spec_head_schema "[D<N.3sg>]") {verb} {verb})"#),
        ),
    ] {
        let tree = Tree::parse(&tree).unwrap();
        let err = parser.semantics(&words(sentence.trim_end()), &tree).err();
        assert!(
            matches!(err, Some(hpsg_parser::SemError::Arity { .. })),
            "{tree:?}: {err:?}"
        );
    }
}

#[test]
fn rules_applied_top_down_give_the_parsers_sign() {
    let env = Env::new();
    let g = env.grammar();
    let words = words("John\tjohn\tNNP\nruns\trun\tVBZ");
    let tree = Tree::parse(JOHN_RUNS).unwrap();
    let mut parser = Parser::new(env.pkg.clone());
    let sem = parser.semantics(&words, &tree).unwrap();

    let mut ws = Workspace::new(env.pkg.ts.clone());
    let root = ws.new_node(TypeId::BOT);
    assert!(g.1.ws_apply_root(g.0, &mut ws, root, 0).unwrap());
    let (l, r) = (ws.new_node(TypeId::BOT), ws.new_node(TypeId::BOT));
    assert!(
        g.1.ws_apply_rule(g.0, &mut ws, "subj_head_schema", root, &[l, r], 0)
            .unwrap()
    );
    // The appends of QUE and PHON are suspended until the words are known.
    assert_eq!(ws.suspended().len(), 2);
    let d = ws.new_node(TypeId::BOT);
    assert!(
        g.1.ws_apply_rule(g.0, &mut ws, "empty_spec_head_schema", l, &[d], 0)
            .unwrap()
    );

    // A wrong template fails and changes nothing.
    let before = node_to_string(&mut ws, root).unwrap();
    let m = ws.mark();
    assert!(!env.leaf(&mut ws, r, "[D<N.3sg>]", &words[1], 1));
    ws.undo(m).unwrap();
    ws.release(m).unwrap();
    assert_eq!(node_to_string(&mut ws, root).unwrap(), before);

    assert!(env.leaf(&mut ws, d, "[D<N.3sg>]", &words[0], 0));
    assert!(env.leaf(
        &mut ws,
        r,
        "[NP.nom<VP.bse>]-singular3rd_verb_rule",
        &words[1],
        1
    ));
    assert!(resume(&mut ws));
    assert!(ws.suspended().is_empty());
    assert!(g.1.ws_is_root(g.0, &mut ws, root).unwrap());

    let expected = ws.import(&parser.store, sem.root).unwrap();
    assert!(ws.equivalent(root, expected).unwrap());
    let phon = ws
        .get(root, &parse_path(&env.pkg.ts, r"PHON").unwrap())
        .unwrap()
        .unwrap();
    let (items, tail) = ws.list_items(phon).unwrap().unwrap();
    assert!(tail.is_none());
    let items: Vec<String> = items
        .iter()
        .map(|&h| match ws.atom(h).unwrap() {
            Some(Atom::String(s)) => s.to_string(),
            a => panic!("{a:?}"),
        })
        .collect();
    assert_eq!(items, ["John", "runs"]);

    // Errors and failures of applications.
    assert!(matches!(
        g.1.ws_apply_rule(g.0, &mut ws, "no_such_schema", root, &[l], 0),
        Err(ApplyError::UnknownRule(_))
    ));
    assert!(matches!(
        g.1.ws_apply_rule(g.0, &mut ws, "subj_head_schema", root, &[l], 0),
        Err(ApplyError::Arity { .. })
    ));
    let n = ws.num_handles();
    let before = node_to_string(&mut ws, root).unwrap();
    let x = ws.new_node(TypeId::BOT);
    assert!(
        !g.1.ws_apply_rule(g.0, &mut ws, "head_comp_schema", root, &[l, x], 0)
            .unwrap()
    );
    assert_eq!(node_to_string(&mut ws, root).unwrap(), before);
    assert_eq!(ws.num_handles(), n + 1);
}

/// Most trees give the parser's sign; the others differ only in structure
/// sharing: the parser's `append` makes a mother's empty QUE the same list as
/// a daughter's, the top-down application an equal list of its own.
#[test]
fn gold_trees_built_top_down() {
    let env = Env::new();
    let tokens = std::fs::read_to_string(env.dir.join("testdata/tokens.tsv")).unwrap();
    let trees = std::fs::read_to_string(env.dir.join("testdata/trees.txt")).unwrap();
    let mut parser = Parser::new(env.pkg.clone());
    let mut same = 0;
    let mut n = 0;
    for (i, (sentence, tree)) in tokens.split("\n\n").zip(trees.lines()).enumerate() {
        let words = words(sentence);
        let tree = Tree::parse(tree).unwrap();
        let Ok(sem) = parser.semantics(&words, &tree) else {
            continue;
        };
        n += 1;
        let mut ws = Workspace::new(env.pkg.ts.clone());
        let root = ws.new_node(TypeId::BOT);
        let g = env.grammar();
        assert!(
            g.1.ws_apply_root(g.0, &mut ws, root, 0).unwrap(),
            "sentence {i}"
        );
        let ok = env.build(&mut ws, g, root, &tree, &words, &mut 0) && resume(&mut ws);
        if !ok {
            eprintln!("sentence {i}: failed top-down");
            continue;
        }
        assert!(ws.suspended().is_empty(), "sentence {i}");
        let expected = ws.import(&parser.store, sem.root).unwrap();
        if ws.equivalent(root, expected).unwrap() {
            same += 1;
        } else {
            eprintln!("sentence {i}: different sign");
        }
    }
    eprintln!("{same} of {n} trees give the parser's sign");
    assert!(n == trees.lines().count() && same >= 25);
}

#[test]
fn rules_of_a_separate_file() {
    let env = Env::new();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/inverse_rules.tfs");
    let rules = env
        .pkg
        .load_rules(&std::fs::read_to_string(path).unwrap())
        .unwrap_or_else(|e| panic!("{e}"));
    let inv = (&rules.store, &rules.grammar);
    let g = env.grammar();
    let names: Vec<&str> = rules
        .grammar
        .rules()
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    assert_eq!(names, ["subj_head_schema", "identity"]);
    let words = words("John\tjohn\tNNP\nruns\trun\tVBZ");
    let vform = parse_path(&env.pkg.ts, r"SYNSEM\LOCAL\CAT\HEAD\VFORM").unwrap();

    let mut ws = Workspace::new(env.pkg.ts.clone());
    let root = ws.new_node(TypeId::BOT);
    assert!(inv.1.ws_apply_root(inv.0, &mut ws, root, 0).unwrap());
    let (l, r) = (ws.new_node(TypeId::BOT), ws.new_node(TypeId::BOT));
    // Solutions in order: VFORM fin, then bse (the other alternatives of
    // @union are inconsistent with the root's SLASH).
    let m = ws.mark();
    let vform_of = |ws: &mut Workspace, nth| {
        let ok = inv
            .1
            .ws_apply_rule(inv.0, ws, "subj_head_schema", root, &[l, r], nth)
            .unwrap();
        ok.then(|| {
            let v = ws.get(root, &vform).unwrap().unwrap();
            ws.type_system()
                .type_name(ws.type_of(v).unwrap())
                .to_string()
        })
    };
    assert_eq!(vform_of(&mut ws, 1).as_deref(), Some("hpsg_base"));
    ws.undo(m).unwrap();
    assert_eq!(vform_of(&mut ws, 2), None);
    assert_eq!(vform_of(&mut ws, 0).as_deref(), Some("hpsg_fin"));
    ws.release(m).unwrap();
    // A rule of the grammar below one of the file.
    let d = ws.new_node(TypeId::BOT);
    assert!(
        g.1.ws_apply_rule(g.0, &mut ws, "empty_spec_head_schema", l, &[d], 0)
            .unwrap()
    );
    let r2 = ws.new_node(TypeId::BOT);
    assert!(
        inv.1
            .ws_apply_rule(inv.0, &mut ws, "identity", r, &[r2], 0)
            .unwrap()
    );
    assert!(ws.identical(r, r2).unwrap());
    assert!(env.leaf(&mut ws, d, "[D<N.3sg>]", &words[0], 0));
    assert!(env.leaf(
        &mut ws,
        r,
        "[NP.nom<VP.bse>]-singular3rd_verb_rule",
        &words[1],
        1
    ));
    assert!(resume(&mut ws));
    assert!(ws.suspended().is_empty());
    // The file's root condition holds, the grammar's does not (the file's
    // schema leaves e.g. COMPS of the mother open, but the grammar's root
    // condition can still be unified in).
    assert!(inv.1.ws_is_root(inv.0, &mut ws, root).unwrap());
    assert!(!inv.1.ws_is_root(inv.0, &mut ws, d).unwrap());
    assert!(g.1.ws_is_root(g.0, &mut ws, root).unwrap());

    // Errors of the rule file: an unknown macro, a duplicate rule.
    let e = env
        .pkg
        .load_rules("root($S) := $S = @no_such_macro.")
        .err()
        .unwrap();
    assert!(e.message.contains("no_such_macro"), "{e}");
    let e = env
        .pkg
        .load_rules("unary_rule(a, $D, $M) := $D = $M.\nunary_rule(a, $D, $M) := $D = $M.")
        .err()
        .unwrap();
    assert!(e.message.contains("twice"), "{e}");
}
