//! Parser for feature structure descriptions.
//!
//! ```text
//! disj  ::= conj { ";" conj }      (only where the context allows disjunction)
//! conj  ::= term { "&" term }
//! term  ::= FEAT "\" term          feature value
//!         | type | "list" "(" type ")"
//!         | "$" NAME | "_"          variable (structure sharing) / anonymous
//!         | STRING | INT | FLOAT
//!         | "@" NAME                macro reference (expanded before building)
//!         | "(" disj ")"
//!         | "[" "]" | "[" disj { "," disj } [ "|" disj ] "]"
//! ```
//!
//! Integers are of 60 bits and floats of single precision (a float is
//! rounded to the nearest one).
//!
//! A description is turned into a feature structure by unification, so
//! appropriateness and value constraints are enforced, and an unsatisfiable
//! description is reported as inconsistent.

use std::fmt;

use rustc_hash::FxHashMap;
use tfs_core::{FsDb, FsPtr, NodeRef, Store, TypeId, Unifier, ValueSpec};

use crate::lexer::{ParseError, Parser, Tok};

#[derive(Clone, Debug)]
pub struct Term {
    pub kind: TermKind,
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug)]
pub enum TermKind {
    Type(String),
    ListOf(String),
    Feat(String, Box<Term>),
    Var(String),
    Anon,
    And(Vec<Term>),
    List(Vec<Term>, Option<Box<Term>>),
    Str(String),
    Int(i64),
    Float(f64),
    /// `@name`; must be expanded before building.
    Macro(String),
    /// Disjunction; must be resolved before building.
    Or(Vec<Term>),
    /// `name(arg, ...)`, a relation call in a grammar rule; not a feature
    /// structure.
    Call(String, Vec<Term>),
}

/// An error in a description: its position and kind.
#[derive(Clone, Debug, PartialEq)]
pub struct FsError {
    pub line: u32,
    pub col: u32,
    pub kind: FsErrorKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FsErrorKind {
    /// Not in the syntax of descriptions.
    Syntax(String),
    UnknownType(String),
    UnknownFeature(String),
    IntegerOutOfRange,
    /// A float beyond the range of single precision.
    FloatOutOfRange,
    /// A string literal not in the store's symbols (see [`intern_strings`]).
    StringNotInterned(String),
    /// The description cannot be satisfied (unification failed).
    Inconsistent,
    /// A macro reference, a disjunction or a relation where none is allowed.
    Unexpanded,
    /// A database defines the name twice.
    DuplicateName(String),
}

impl FsError {
    fn at(t: &Term, kind: FsErrorKind) -> Self {
        FsError {
            line: t.line,
            col: t.col,
            kind,
        }
    }
}

impl fmt::Display for FsErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FsErrorKind::Syntax(m) => write!(f, "{m}"),
            FsErrorKind::UnknownType(name) => write!(f, "unknown type `{name}`"),
            FsErrorKind::UnknownFeature(name) => write!(f, "unknown feature `{name}`"),
            FsErrorKind::IntegerOutOfRange => write!(f, "integer out of range"),
            FsErrorKind::FloatOutOfRange => write!(f, "float out of range"),
            FsErrorKind::StringNotInterned(s) => write!(f, "string {s:?} not interned"),
            FsErrorKind::Inconsistent => write!(f, "inconsistent description"),
            FsErrorKind::Unexpanded => write!(f, "macro, disjunction or relation not allowed here"),
            FsErrorKind::DuplicateName(name) => write!(f, "`{name}` is defined twice"),
        }
    }
}

impl fmt::Display for FsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.kind)
    }
}

impl std::error::Error for FsError {}

impl From<ParseError> for FsError {
    fn from(e: ParseError) -> Self {
        FsError {
            line: e.line,
            col: e.col,
            kind: FsErrorKind::Syntax(e.message),
        }
    }
}

/// The depth of terms nested in one another (features of a path, lists,
/// parentheses) that a description may have: deeper ones are an error, as
/// parsing and building them recurse (on a thread's stack, which may be
/// small; see [`parse_term_deep`] for deeper ones).
pub(crate) const MAX_DEPTH: usize = 256;

impl Parser<'_> {
    /// A disjunction of conjunctions.
    pub fn disj(&mut self) -> Result<Term, ParseError> {
        let (line, col) = (self.line, self.col);
        let mut terms = vec![self.conj()?];
        while self.tok == Tok::Semi {
            self.advance()?;
            terms.push(self.conj()?);
        }
        Ok(if terms.len() == 1 {
            terms.pop().unwrap()
        } else {
            Term {
                kind: TermKind::Or(terms),
                line,
                col,
            }
        })
    }

    pub fn conj(&mut self) -> Result<Term, ParseError> {
        let (line, col) = (self.line, self.col);
        let mut terms = vec![self.term()?];
        while self.tok == Tok::Amp {
            self.advance()?;
            terms.push(self.term()?);
        }
        Ok(if terms.len() == 1 {
            terms.pop().unwrap()
        } else {
            Term {
                kind: TermKind::And(terms),
                line,
                col,
            }
        })
    }

    fn term(&mut self) -> Result<Term, ParseError> {
        if self.depth >= self.max_depth {
            let max = self.max_depth;
            return Err(self.error(format!("terms nested more than {max} deep")));
        }
        self.depth += 1;
        let t = crate::recurse(|| self.term_inside());
        self.depth -= 1;
        t
    }

    fn term_inside(&mut self) -> Result<Term, ParseError> {
        let (line, col) = (self.line, self.col);
        let kind = match self.advance()? {
            Tok::Ident(name) => {
                if self.tok == Tok::Backslash {
                    self.advance()?;
                    TermKind::Feat(name, Box::new(self.term()?))
                } else if name == "_" {
                    TermKind::Anon
                } else if name != "list" && self.tok == Tok::LParen {
                    self.advance()?;
                    let mut args = vec![self.disj()?];
                    while self.tok == Tok::Comma {
                        self.advance()?;
                        args.push(self.disj()?);
                    }
                    self.expect(Tok::RParen)?;
                    TermKind::Call(name, args)
                } else if name == "list" && self.tok == Tok::LParen {
                    self.advance()?;
                    let elem = match self.advance()? {
                        Tok::Ident(e) => e,
                        _ => {
                            return Err(self.error("expected an element type"));
                        }
                    };
                    self.expect(Tok::RParen)?;
                    TermKind::ListOf(elem)
                } else {
                    TermKind::Type(name)
                }
            }
            Tok::Var(v) => TermKind::Var(v),
            Tok::Str(s) => TermKind::Str(s),
            Tok::Int(i) => TermKind::Int(i),
            Tok::Float(x) => TermKind::Float(x),
            Tok::Macro(name) => TermKind::Macro(name),
            Tok::LParen => {
                let t = self.disj()?;
                self.expect(Tok::RParen)?;
                return Ok(t);
            }
            Tok::LBrack => {
                let mut items = Vec::new();
                let mut tail = None;
                if self.tok != Tok::RBrack {
                    items.push(self.disj()?);
                    while self.tok == Tok::Comma {
                        self.advance()?;
                        items.push(self.disj()?);
                    }
                    if self.tok == Tok::Bar {
                        self.advance()?;
                        tail = Some(Box::new(self.disj()?));
                    }
                }
                self.expect(Tok::RBrack)?;
                TermKind::List(items, tail)
            }
            tok => {
                return Err(self.lex.error(
                    line,
                    col,
                    format!("expected a feature structure, found {tok}"),
                ));
            }
        };
        Ok(Term { kind, line, col })
    }
}

/// Parses a description into a term.
pub fn parse_term(src: &str) -> Result<Term, ParseError> {
    parse_term_deep(src, MAX_DEPTH)
}

/// Parses a description into a term of terms nested at most `max_depth`
/// deep (each level takes about 2 KB of stack, to parse and to build).
pub(crate) fn parse_term_deep(src: &str, max_depth: usize) -> Result<Term, ParseError> {
    let mut p = Parser::new(src)?;
    p.max_depth = max_depth;
    let t = p.disj()?;
    if p.tok != Tok::Eof {
        return Err(p.unexpected("end of input"));
    }
    Ok(t)
}

/// Builds terms as temporary nodes of a unifier generation.  Variables are
/// shared among all terms built by one builder.
pub struct TermBuilder<'s> {
    store: &'s Store,
    vars: FxHashMap<String, NodeRef>,
}

impl<'s> TermBuilder<'s> {
    /// The store's symbol table must already contain the strings of the
    /// terms (see [`intern_strings`]).
    pub fn new(store: &'s Store) -> Self {
        TermBuilder {
            store,
            vars: FxHashMap::default(),
        }
    }

    /// Binds a variable (`name` without the `$`) to an existing node.
    pub fn bind(&mut self, name: &str, node: NodeRef) {
        self.vars.insert(name.to_string(), node);
    }

    /// The node of a variable, created (most general) if new.
    pub fn var(&mut self, u: &mut Unifier, name: &str) -> NodeRef {
        *self
            .vars
            .entry(name.to_string())
            .or_insert_with(|| u.new_type(TypeId::BOT))
    }

    pub fn build(&mut self, u: &mut Unifier, t: &Term) -> Result<NodeRef, FsError> {
        // (called at each level of the term)
        crate::recurse(|| self.build_term(u, t))
    }

    fn build_term(&mut self, u: &mut Unifier, t: &Term) -> Result<NodeRef, FsError> {
        let ts = self.store.type_system();
        let inconsistent = || FsError::at(t, FsErrorKind::Inconsistent);
        Ok(match &t.kind {
            TermKind::Type(name) => {
                let ty = ts
                    .type_id(name)
                    .ok_or_else(|| FsError::at(t, FsErrorKind::UnknownType(name.clone())))?;
                u.new_type(ty)
            }
            TermKind::ListOf(name) => {
                let ty = ts
                    .type_id(name)
                    .ok_or_else(|| FsError::at(t, FsErrorKind::UnknownType(name.clone())))?;
                u.new_value(ValueSpec::List(ty))
            }
            TermKind::Feat(name, value) => {
                let f = ts
                    .feat_id(name)
                    .ok_or_else(|| FsError::at(t, FsErrorKind::UnknownFeature(name.clone())))?;
                let n = u.new_type(TypeId::BOT);
                let slot = u.feature(self.store, n, f).ok_or_else(inconsistent)?;
                let v = self.build(u, value)?;
                if !u.unify(self.store, slot, v) {
                    return Err(inconsistent());
                }
                n
            }
            TermKind::Var(name) => self.var(u, name),
            TermKind::Anon => u.new_type(TypeId::BOT),
            TermKind::And(terms) => {
                let n = self.build(u, &terms[0])?;
                for t in &terms[1..] {
                    let m = self.build(u, t)?;
                    // (m into n: the chain of forwarded nodes from n does not
                    // grow with each conjunct)
                    if !u.unify(self.store, m, n) {
                        return Err(FsError::at(t, FsErrorKind::Inconsistent));
                    }
                }
                n
            }
            TermKind::List(items, tail) => {
                let elems = items
                    .iter()
                    .map(|i| self.build(u, i))
                    .collect::<Result<Vec<_>, _>>()?;
                let tail = match tail {
                    Some(t) => {
                        // The tail of a list is a list.
                        let n = self.build(u, t)?;
                        let l = u.new_value(ValueSpec::List(TypeId::BOT));
                        if !u.unify(self.store, n, l) {
                            return Err(FsError::at(t, FsErrorKind::Inconsistent));
                        }
                        Some(n)
                    }
                    None => None,
                };
                u.new_list(&elems, tail)
            }
            TermKind::Str(s) => u.new_string(
                (self.store.symbols.id(s))
                    .ok_or_else(|| FsError::at(t, FsErrorKind::StringNotInterned(s.clone())))?,
            ),
            TermKind::Int(i) => u
                .new_int(*i)
                .ok_or_else(|| FsError::at(t, FsErrorKind::IntegerOutOfRange))?,
            TermKind::Float(x) => u
                .new_float(*x as f32)
                .ok_or_else(|| FsError::at(t, FsErrorKind::FloatOutOfRange))?,
            TermKind::Macro(_) | TermKind::Or(_) | TermKind::Call(..) => {
                return Err(FsError::at(t, FsErrorKind::Unexpanded));
            }
        })
    }
}

/// Interns the string literals of a term.
pub fn intern_strings(store: &mut Store, t: &Term) {
    for_each_string(t, &mut |s| {
        store.symbols.intern(s);
    });
}

/// Calls `f` on each string literal of a term.
pub fn for_each_string(t: &Term, f: &mut impl FnMut(&str)) {
    match &t.kind {
        TermKind::Str(s) => f(s),
        TermKind::Feat(_, v) => for_each_string(v, f),
        TermKind::And(ts) | TermKind::Or(ts) | TermKind::Call(_, ts) => {
            ts.iter().for_each(|t| for_each_string(t, f))
        }
        TermKind::List(items, tail) => {
            items.iter().for_each(|t| for_each_string(t, f));
            if let Some(t) = tail {
                for_each_string(t, f);
            }
        }
        _ => {}
    }
}

/// Parses a description and stores the feature structure it denotes.
pub fn parse_fs(store: &mut Store, u: &mut Unifier, src: &str) -> Result<FsPtr, FsError> {
    let term = parse_term(src)?;
    intern_strings(store, &term);
    u.reset(store);
    let root = TermBuilder::new(store).build(u, &term)?;
    Ok(u.copy_out(store, root))
}

/// Parses a database of named feature structures:
///
/// ```text
/// db    ::= { entry }
/// entry ::= NAME ":=" conj "."        NAME is an identifier or a string
/// ```
///
/// Variables are local to an entry.
pub fn parse_fs_db(store: &mut Store, u: &mut Unifier, src: &str) -> Result<FsDb, FsError> {
    crate::with_stack(|| parse_fs_db_in(store, u, src))
}

fn parse_fs_db_in(store: &mut Store, u: &mut Unifier, src: &str) -> Result<FsDb, FsError> {
    let mut p = Parser::new(src)?;
    let mut db = FsDb::new();
    while p.tok != Tok::Eof {
        let (line, col) = (p.line, p.col);
        let name = match p.advance()? {
            Tok::Ident(s) | Tok::Str(s) => s,
            _ => return Err(p.lex.error(line, col, "expected an entry name").into()),
        };
        p.expect(Tok::Define)?;
        let term = p.conj()?;
        p.expect(Tok::Dot)?;
        intern_strings(store, &term);
        u.reset(store);
        let root = TermBuilder::new(store).build(u, &term)?;
        let fs = u.copy_out(store, root);
        if !db.insert(&name, fs) {
            return Err(FsError {
                line,
                col,
                kind: FsErrorKind::DuplicateName(name),
            });
        }
    }
    Ok(db)
}
