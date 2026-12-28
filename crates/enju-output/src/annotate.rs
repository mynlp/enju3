//! Building the elements of a sentence along its derivation tree.

use std::sync::Arc;

use hpsg_parser::{Outcome, Parser, Semantics, SentenceAnalysis, Tree, Word, node};
use rustc_hash::FxHashMap;
use tfs_core::{FsPtr, Lookup, Node, Step, TypeId, TypeSystem, ValueSpec};

use crate::config::{Cond, Label, Output, TypeTest, Verb, VerbFeature};
use crate::pas::{Arg, WordRelations};
use crate::{
    Element, ElementKind, EnjuOutput, OutputError, Relations, SentenceOutput, failure_status,
    parse_status,
};

// Names and values of Enju's output format.

/// The extra category (`xcat`) of the phrases of coordination rules.
const COORDINATION_XCAT: &str = "COOD";
/// The value of an argument that is not a word of the sentence.
const UNKNOWN_ARGUMENT: &str = "unk";
/// The attributes of a verb's features, and the type of a verb without one.
const TENSE: &str = "tense";
const ASPECT: &str = "aspect";
const TYPE: &str = "type";
const NO_TYPE: &str = "none";
/// Significant digits of a sentence's figure of merit (`fom`).
const FOM_DIGITS: i32 = 6;
/// The longest chain of relations that pass verb features (a relation's
/// argument's to it, as an auxiliary's to its verb) followed.
const MAX_PASSES: usize = 8;

// ---------------------------------------------------------------------------
// Building the elements

/// Builds the output of the sentences of a document, numbering their
/// sentences, phrases and words (`s0`, `c0`, `t0`...).
pub struct Annotator {
    output: Arc<EnjuOutput>,
    sentences: usize,
    phrases: usize,
    words: usize,
}

/// Why the elements of a tree could not be built: the sentence's (the
/// configuration does not cover it: what is missing), or an error of the
/// configuration.
enum AnnotateError {
    Sentence(String),
    Config(OutputError),
}

impl From<String> for AnnotateError {
    fn from(reason: String) -> Self {
        AnnotateError::Sentence(reason)
    }
}

impl From<&str> for AnnotateError {
    fn from(reason: &str) -> Self {
        AnnotateError::Sentence(reason.to_string())
    }
}

fn config(e: &str) -> AnnotateError {
    AnnotateError::Config(OutputError(e.to_string()))
}

/// A subtree being built: its element, its semantic head word and the
/// arguments of its words not yet resolved (word, argument index, argument word).
struct Sub {
    element: Element,
    head: usize,
    pending: Vec<(usize, usize, usize)>,
}

impl Annotator {
    pub fn new(output: Arc<EnjuOutput>) -> Self {
        Annotator {
            output,
            sentences: 0,
            phrases: 0,
            words: 0,
        }
    }

    /// Numbers sentences, phrases and words from 0 again.
    pub fn reset_ids(&mut self) {
        (self.sentences, self.phrases, self.words) = (0, 0, 0);
    }

    pub fn enju_output(&self) -> &EnjuOutput {
        &self.output
    }

    /// The outputs of the analysis of a sentence: one, or one per parse of
    /// the n best (with the same id).
    pub fn analysis(
        &mut self,
        parser: &mut Parser,
        words: &[Word],
        analysis: &SentenceAnalysis,
    ) -> Result<Vec<SentenceOutput>, OutputError> {
        Ok(match &analysis.outcome {
            Outcome::Parsed(parses) => {
                let parses: Vec<_> = parses
                    .iter()
                    .map(|a| (&a.tree, &a.semantics, a.score))
                    .collect();
                self.alternatives(parser, words, &parses)?
            }
            Outcome::Fragmental(a) => {
                let frags: Vec<_> = a.fragments.iter().map(|(f, s)| (&f.tree, s)).collect();
                vec![self.fragments(parser, words, &frags, Some(a.score))?]
            }
            Outcome::Failed(f) => vec![self.failure(failure_status(f))],
        })
    }

    /// The output of a sentence that was not parsed.
    pub fn failure(&mut self, status: &str) -> SentenceOutput {
        self.output(status, None, Vec::new(), Vec::new())
    }

    /// The output of the next sentence (its attributes: id, status and the
    /// figure of merit if any).
    fn output(
        &mut self,
        status: &str,
        fom: Option<f64>,
        trees: Vec<Element>,
        relations: Vec<Relations>,
    ) -> SentenceOutput {
        let mut attrs = vec![
            ("id".to_string(), format!("s{}", self.sentences)),
            ("parse_status".to_string(), status.to_string()),
        ];
        self.sentences += 1;
        if let Some(f) = fom {
            attrs.push(("fom".to_string(), significant(f, FOM_DIGITS)));
        }
        SentenceOutput {
            status: status.to_string(),
            reason: None,
            attrs,
            trees,
            relations,
        }
    }

    /// The output of a sentence whose elements could not be built.
    fn not_covered(&mut self, fom: Option<f64>, reason: String) -> SentenceOutput {
        SentenceOutput {
            reason: Some(reason),
            ..self.output(parse_status::XML_ERROR, fom, Vec::new(), Vec::new())
        }
    }

    /// The output of a sentence parsed as `tree`, with its semantics.
    pub fn sentence(
        &mut self,
        parser: &mut Parser,
        words: &[Word],
        tree: &Tree,
        sem: &Semantics,
        fom: Option<f64>,
    ) -> Result<SentenceOutput, OutputError> {
        let rels = self.output.relations(parser, sem);
        Ok(
            match self.annotate(parser, words, tree, sem, &rels, false) {
                Ok(root) => self.output(
                    parse_status::SUCCESS,
                    fom,
                    vec![root],
                    vec![Relations::of(&rels, sem.start)],
                ),
                Err(AnnotateError::Sentence(reason)) => self.not_covered(fom, reason),
                Err(AnnotateError::Config(e)) => return Err(e),
            },
        )
    }

    /// The outputs of alternative parses of a sentence (n-best, best first),
    /// each a `sentence` with the same id.
    pub fn alternatives(
        &mut self,
        parser: &mut Parser,
        words: &[Word],
        parses: &[(&Tree, &Semantics, f64)],
    ) -> Result<Vec<SentenceOutput>, OutputError> {
        let first = self.sentences;
        parses
            .iter()
            .map(|&(tree, sem, fom)| {
                self.sentences = first;
                self.sentence(parser, words, tree, sem, Some(fom))
            })
            .collect()
    }

    /// The output of a fragmental parse: the fragments' trees, each with its
    /// semantics, in the order of the words.
    pub fn fragments(
        &mut self,
        parser: &mut Parser,
        words: &[Word],
        fragments: &[(&Tree, &Semantics)],
        fom: Option<f64>,
    ) -> Result<SentenceOutput, OutputError> {
        let rels: Vec<WordRelations> = (fragments.iter())
            .map(|(_, sem)| self.output.relations(parser, sem))
            .collect();
        let trees: Result<Vec<Element>, AnnotateError> = (fragments.iter().zip(&rels))
            .map(|((tree, sem), r)| self.annotate(parser, words, tree, sem, r, true))
            .collect();
        Ok(match trees {
            Ok(trees) => {
                let relations = (fragments.iter().zip(&rels))
                    .map(|((_, sem), r)| Relations::of(r, sem.start))
                    .collect();
                self.output(parse_status::FRAGMENTAL, fom, trees, relations)
            }
            Err(AnnotateError::Sentence(reason)) => self.not_covered(fom, reason),
            Err(AnnotateError::Config(e)) => return Err(e),
        })
    }

    fn annotate(
        &mut self,
        parser: &mut Parser,
        words: &[Word],
        tree: &Tree,
        sem: &Semantics,
        rels: &WordRelations,
        fragment: bool,
    ) -> Result<Element, AnnotateError> {
        let output = self.output.clone();
        let mut cx = Context {
            parser,
            out: &output.out,
            words,
            sem,
            rels,
            word_ids: Vec::new(),
            templates: Vec::new(),
            arg_ids: FxHashMap::default(),
            max_proj: FxHashMap::default(),
        };
        let mut pos = sem.start;
        let sub = self.build(&mut cx, tree, &[], &mut pos)?;
        let root_id = attr(&sub.element, "id").to_string();
        for (w, k, a) in sub.pending {
            // the head of a fragment is not a non-head daughter
            let id = match cx.max_proj.get(&a) {
                Some(id) => id.clone(),
                None if fragment && a == sub.head => root_id.clone(),
                None => return Err("an argument without a maximal projection".into()),
            };
            cx.arg_ids.insert((w, k), id);
        }
        let features = cx.verb_features();
        let mut root = sub.element;
        cx.fill_words(&mut root, &features)?;
        Ok(root)
    }

    fn build(
        &mut self,
        cx: &mut Context,
        tree: &Tree,
        path: &[Step],
        pos: &mut usize,
    ) -> Result<Sub, AnnotateError> {
        let pkg = cx.parser.package.clone();
        let id = format!("c{}", self.phrases);
        self.phrases += 1;
        match tree {
            Tree::Lexical(template) => {
                let i = *pos;
                *pos += 1;
                let tid = format!("t{}", self.words);
                self.words += 1;
                cx.word_ids.push(tid.clone());
                cx.templates.push(template.clone());
                let sign = cx.sem.words[i - cx.sem.start];
                let cat = cx.phrase_cat(sign)?;
                let out = cx.out;
                let xcat = cx.labels(&out.xcat, sign, None);
                let tok = Element {
                    kind: ElementKind::Tok,
                    attrs: vec![("id".into(), tid.clone())],
                    start: i,
                    end: i + 1,
                    children: Vec::new(),
                    sign: None,
                };
                let pending = match &cx.rels.pas[i - cx.sem.start] {
                    Some(p) => (p.args.iter().enumerate())
                        .filter_map(|(k, (_, a))| match a {
                            Arg::Word(a) => Some((i, k, *a)),
                            Arg::Unknown => None,
                        })
                        .collect(),
                    None => Vec::new(),
                };
                Ok(Sub {
                    element: Element {
                        kind: ElementKind::Cons,
                        attrs: cons_attrs(&id, &cat, &xcat, &tid, &tid, ""),
                        start: i,
                        end: i + 1,
                        children: vec![tok],
                        sign: Some(sign),
                    },
                    head: i,
                    pending,
                })
            }
            Tree::Rule(name, dtrs) => {
                let r = (pkg.grammar.rule_index(name))
                    .ok_or_else(|| config(&format!("unknown rule `{name}`")))?;
                let paths = (pkg.daughter_paths(r))
                    .ok_or_else(|| config("no [semantics] in the grammar configuration"))?;
                let mut subs = Vec::new();
                for (d, dtr) in dtrs.iter().enumerate() {
                    let p = [path, paths[d].as_slice()].concat();
                    subs.push(self.build(cx, dtr, &p, pos)?);
                }
                let sign =
                    node(&cx.parser.store, cx.sem.root, path).ok_or("a sign not in the root")?;
                let cat = cx.phrase_cat(sign)?;
                let cood = cx.out.coordination.contains(name);
                let out = cx.out;
                let xcat = cx.labels(&out.xcat, sign, cood.then_some(COORDINATION_XCAT));
                let schema = name
                    .strip_suffix(cx.out.schema_suffix.as_str())
                    .unwrap_or(name);
                let id_of = |s: &Sub| attr(&s.element, "id").to_string();
                let (head, sem_head, head_word, pending) = if subs.len() == 1 {
                    let s = &subs[0];
                    (id_of(s), id_of(s), s.head, s.pending.clone())
                } else {
                    let (l, rt) = (&subs[0], &subs[1]);
                    let mut pending = Vec::new();
                    for &(w, k, a) in &l.pending {
                        if a == rt.head {
                            cx.arg_ids.insert((w, k), id_of(rt));
                        } else {
                            pending.push((w, k, a));
                        }
                    }
                    for &(w, k, a) in &rt.pending {
                        if a == l.head {
                            cx.arg_ids.insert((w, k), id_of(l));
                        } else {
                            pending.push((w, k, a));
                        }
                    }
                    // the head daughter: the one that is the mother's head
                    // daughter (the same node, whatever the paths)
                    let store = &cx.parser.store;
                    let at = |p: &[Step]| node(store, sign, p).map(|n| store.id(n));
                    let head_dtr = at(&cx.out.head_daughter);
                    let h = if head_dtr.is_some() && head_dtr == at(&paths[0]) {
                        0
                    } else {
                        1
                    };
                    let nh = &subs[1 - h];
                    cx.max_proj.insert(nh.head, id_of(nh));
                    let s = match cx.position(sign) {
                        Some(p) if p == l.head => 0,
                        Some(p) if p == rt.head => 1,
                        _ => h,
                    };
                    (id_of(&subs[h]), id_of(&subs[s]), subs[s].head, pending)
                };
                let (start, end) = (subs[0].element.start, subs.last().unwrap().element.end);
                Ok(Sub {
                    element: Element {
                        kind: ElementKind::Cons,
                        attrs: cons_attrs(&id, &cat, &xcat, &head, &sem_head, schema),
                        start,
                        end,
                        children: subs.into_iter().map(|s| s.element).collect(),
                        sign: Some(sign),
                    },
                    head: head_word,
                    pending,
                })
            }
        }
    }
}

fn cons_attrs(
    id: &str,
    cat: &str,
    xcat: &str,
    head: &str,
    sem_head: &str,
    schema: &str,
) -> Vec<(String, String)> {
    let mut a = vec![
        ("id".to_string(), id.to_string()),
        ("cat".to_string(), cat.to_string()),
        ("xcat".to_string(), xcat.to_string()),
        ("head".to_string(), head.to_string()),
        ("sem_head".to_string(), sem_head.to_string()),
    ];
    if !schema.is_empty() {
        a.push(("schema".to_string(), schema.to_string()));
    }
    a
}

fn attr<'a>(e: &'a Element, name: &str) -> &'a str {
    e.attrs
        .iter()
        .find(|(k, _)| k == name)
        .map_or("", |(_, v)| v)
}

struct Context<'a> {
    parser: &'a mut Parser,
    out: &'a Output,
    words: &'a [Word],
    sem: &'a Semantics,
    rels: &'a WordRelations,
    /// `t` ids and template names of the words.
    word_ids: Vec<String>,
    templates: Vec<String>,
    /// Phrase ids of resolved arguments, by (word, argument index).
    arg_ids: FxHashMap<(usize, usize), String>,
    /// The highest phrase each word heads as a non-head daughter.
    max_proj: FxHashMap<usize, String>,
}

/// Tense, aspect and type of a verb.
#[derive(Clone, Default)]
struct VerbFeatures {
    tense: Option<String>,
    aspect: Vec<String>,
    ptype: Option<TypeId>,
}

impl Context<'_> {
    fn ts(&self) -> &TypeSystem {
        self.parser.store.type_system()
    }

    fn unifiable(&mut self, a: FsPtr, b: FsPtr) -> bool {
        self.parser.unifiable(a, b)
    }

    /// The type of the node at `path` (the most general one if implicit).
    fn type_at(&self, fs: FsPtr, path: &[Step]) -> Option<TypeId> {
        let store = &self.parser.store;
        match store.follow_path(fs, path) {
            Lookup::Node(n) => Some(store.type_of(n)),
            Lookup::Implicit(ValueSpec::Type(t)) => Some(t),
            Lookup::Implicit(ValueSpec::List(_)) => Some(TypeId::LIST),
            Lookup::NotAppropriate => None,
        }
    }

    fn holds(&mut self, conds: &[Cond], sign: FsPtr, relation: Option<TypeId>) -> bool {
        for c in conds {
            if let Some(d) = c.unifies
                && !self.unifiable(d, sign)
            {
                return false;
            }
            if let Some(d) = c.not_unifies
                && self.unifiable(d, sign)
            {
                return false;
            }
            if let Some((p, test)) = &c.path {
                let Some(t) = self.type_at(sign, p) else {
                    return false;
                };
                let ok = match *test {
                    TypeTest::Is(x) => t == x,
                    TypeTest::Under(x) => self.ts().subsumes(x, t),
                };
                if !ok {
                    return false;
                }
            }
            let ts = self.parser.store.type_system();
            if let Some(x) = c.relation_under
                && !relation.is_some_and(|r| ts.subsumes(x, r))
            {
                return false;
            }
            if let Some(x) = c.relation_not_under
                && relation.is_some_and(|r| ts.subsumes(x, r))
            {
                return false;
            }
            if relation.is_some_and(|r| c.relation_is_not.contains(&r)) {
                return false;
            }
        }
        true
    }

    fn head_symbol(&self, sign: FsPtr) -> Option<String> {
        let t = self.type_at(sign, &self.out.head)?;
        self.out.head_symbols.get(&t).cloned()
    }

    fn phrase_cat(&mut self, sign: FsPtr) -> Result<String, String> {
        let head = self.head_symbol(sign);
        let out = self.out;
        for l in &out.phrase_cat {
            if !l.heads.is_empty() && !head.as_ref().is_some_and(|h| l.heads.contains(h)) {
                continue;
            }
            if self.holds(&l.when, sign, None) {
                if !l.label.contains("{head}") {
                    return Ok(l.label.clone());
                }
                let h = head.as_ref().ok_or("a phrase with an unknown head type")?;
                return Ok(l.label.replace("{head}", h));
            }
        }
        Err("no phrase category".into())
    }

    /// The labels of all rules that hold, space-separated, after `first`.
    fn labels(&mut self, rules: &[Label], sign: FsPtr, first: Option<&str>) -> String {
        let mut out: Vec<String> = first.into_iter().map(str::to_string).collect();
        for l in rules {
            if self.holds(&l.when, sign, None) {
                out.push(l.label.clone());
            }
        }
        out.join(" ")
    }

    /// The position of the semantic head word of a sign.
    fn position(&self, sign: FsPtr) -> Option<usize> {
        let store = &self.parser.store;
        match node(store, sign, &self.out.head_position).map(|n| store.node(n)) {
            Some(Node::Int(i)) => Some(i as usize),
            _ => None,
        }
    }

    /// Tense, aspect and type of each verb, from its own sign and the signs
    /// of words whose relations pass theirs to it.
    fn verb_features(&mut self) -> FxHashMap<usize, VerbFeatures> {
        let mut out = FxHashMap::default();
        let cf = self.out;
        let Some(v) = &cf.verb else {
            return out;
        };
        for w in 0..self.sem.words.len() {
            if let Some(rel) = self.rels.relations[w] {
                self.coerce(v, rel, self.sem.words[w], &mut out, 0);
            }
        }
        out
    }

    fn coerce(
        &mut self,
        v: &Verb,
        rel: FsPtr,
        sign: FsPtr,
        out: &mut FxHashMap<usize, VerbFeatures>,
        depth: usize,
    ) {
        if depth > MAX_PASSES {
            return;
        }
        let rt = self.parser.store.type_of(rel);
        if self.ts().subsumes(v.relation_under, rt) {
            let Some(Node::Int(w)) = node(&self.parser.store, rel, &self.out.pas.argument_position)
                .map(|n| self.parser.store.node(n))
            else {
                return;
            };
            let mut f = out.get(&(w as usize)).cloned().unwrap_or_default();
            // The first rule that applies; a contribution that contradicts
            // the features so far is ignored as a whole.
            for r in &v.rules {
                if self.holds(&r.when, sign, None) {
                    match r.feature {
                        VerbFeature::Tense => match &f.tense {
                            Some(t) if *t != r.value => return,
                            _ => f.tense = Some(r.value.clone()),
                        },
                        VerbFeature::Aspect => {
                            if !f.aspect.contains(&r.value) {
                                f.aspect.push(r.value.clone());
                            }
                        }
                    }
                    break;
                }
            }
            if let Some(t) = self.type_at(sign, &v.type_path) {
                f.ptype = match f.ptype {
                    None => Some(t),
                    Some(p) => match self.ts().glb(p, t) {
                        Some(g) => Some(g),
                        None => return,
                    },
                };
            }
            out.insert(w as usize, f);
            return;
        }
        for &(r, feat) in &v.pass {
            if rt == r
                && let Lookup::Node(a) = self.parser.store.feature(rel, feat)
            {
                self.coerce(v, a, sign, out, depth + 1);
            }
        }
    }

    /// Adds the attributes of the `tok` elements.
    fn fill_words(
        &mut self,
        e: &mut Element,
        features: &FxHashMap<usize, VerbFeatures>,
    ) -> Result<(), String> {
        for c in &mut e.children {
            self.fill_words(c, features)?;
        }
        if e.kind != ElementKind::Tok {
            return Ok(());
        }
        let i = e.start;
        let j = i - self.sem.start;
        let sign = self.sem.words[j];
        let w = &self.words[i];
        let pkg = self.parser.package.clone();
        let template = self.templates[j].clone();
        let mut a = vec![
            (
                "cat".to_string(),
                self.head_symbol(sign)
                    .ok_or("a word with an unknown head type")?,
            ),
            (
                "pos".to_string(),
                w.get("pos").unwrap_or_default().to_string(),
            ),
            (
                "base".to_string(),
                w.get("base").unwrap_or_default().to_string(),
            ),
            ("lexentry".to_string(), template),
        ];
        let rel_type = self.rels.relations[j].map(|r| self.parser.store.type_of(r));
        if let Some(p) = &self.rels.pas[j] {
            a.push(("pred".to_string(), p.pred.clone()));
        }
        if let (Some(v), Some(rt)) = (&self.out.verb, rel_type)
            && pkg.store.type_system().subsumes(v.relation_under, rt)
        {
            let f = features.get(&i).cloned().unwrap_or_default();
            let aspect: Vec<&str> = (v.aspect_order.iter())
                .filter(|x| f.aspect.contains(x))
                .map(String::as_str)
                .collect();
            a.push((
                TENSE.into(),
                f.tense.unwrap_or_else(|| v.tense_default.clone()),
            ));
            a.push((
                ASPECT.into(),
                if aspect.is_empty() {
                    v.aspect_default.clone()
                } else {
                    aspect.join("-")
                },
            ));
            let ptype = f.ptype.and_then(|t| self.table_value(TYPE, t));
            a.push((TYPE.into(), ptype.unwrap_or_else(|| NO_TYPE.into())));
        }
        let out = self.out;
        for attr in &out.word {
            let mut value = None;
            for (v, when) in &attr.rules {
                if self.holds(when, sign, rel_type) {
                    value = Some(v.clone());
                    break;
                }
            }
            let Some(mut value) = value else { continue };
            if value.contains("{type}") {
                let sym = self
                    .type_at(sign, &attr.path)
                    .and_then(|t| attr.table.get(&t).cloned());
                let Some(sym) = sym else { continue };
                value = value.replace("{type}", &sym);
            }
            a.push((attr.name.clone(), value));
        }
        if let Some(p) = &self.rels.pas[j] {
            for (k, (label, arg)) in p.args.iter().enumerate() {
                let v = match arg {
                    Arg::Unknown => UNKNOWN_ARGUMENT.to_string(),
                    Arg::Word(_) => self
                        .arg_ids
                        .get(&(i, k))
                        .cloned()
                        .ok_or("an unresolved argument")?,
                };
                a.push((label.clone(), v));
            }
        }
        e.attrs.extend(a);
        Ok(())
    }

    /// The symbol of a type in the table of the word attribute `name`.
    fn table_value(&self, name: &str, t: TypeId) -> Option<String> {
        self.out
            .word
            .iter()
            .find(|w| w.name == name)?
            .table
            .get(&t)
            .cloned()
    }
}

/// `x` with `digits` significant digits, without trailing zeros (as `%g`).
fn significant(x: f64, digits: i32) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x}");
    }
    let decimals = (digits - 1 - x.abs().log10().floor() as i32).max(0) as usize;
    let s = format!("{x:.decimals$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}
