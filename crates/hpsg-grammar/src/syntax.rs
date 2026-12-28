//! Syntax of grammar files.
//!
//! ```text
//! file  ::= { decl }
//! decl  ::= "@" NAME ":=" disj "."                                   macro
//!         | "binary_rule" "(" NAME "," VAR "," VAR "," VAR ")" ":=" goals "."
//!         | "unary_rule" "(" NAME "," VAR "," VAR ")" ":=" goals "."
//!         | "root" "(" VAR ")" ":=" goals "."
//! goals ::= goal { "," goal }
//! goal  ::= disj "=" disj | "append" "(" disj "," disj "," disj ")"
//! ```
//!
//! Feature structure terms are those of `tfs_text::fs`, with macro
//! references `@NAME` and disjunctions `( ... ; ... )`.

use tfs_text::{ParseError, Parser, Term, TermKind, Tok};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeclKind {
    /// `binary_rule(name, $Left, $Right, $Mother)`
    Binary,
    /// `unary_rule(name, $Daughter, $Mother)`
    Unary,
    /// `root($Sign)`
    Root,
}

#[derive(Clone, Debug)]
pub enum Goal {
    Eq(Term, Term),
    Append(Term, Term, Term),
}

#[derive(Clone, Debug)]
pub struct Decl {
    pub kind: DeclKind,
    /// Rule name (empty for `root`).
    pub name: String,
    /// Variable names of the parameters: daughters then mother, or the sign.
    pub params: Vec<String>,
    pub goals: Vec<Goal>,
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug)]
pub struct MacroDef {
    pub name: String,
    pub body: Term,
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Debug, Default)]
pub struct GrammarSyntax {
    pub macros: Vec<MacroDef>,
    pub decls: Vec<Decl>,
}

pub fn parse_grammar(src: &str) -> Result<GrammarSyntax, ParseError> {
    tfs_text::with_stack(|| parse_grammar_in(src))
}

fn parse_grammar_in(src: &str) -> Result<GrammarSyntax, ParseError> {
    let mut p = Parser::new(src)?;
    let mut g = GrammarSyntax::default();
    while *p.tok() != Tok::Eof {
        let (line, col) = p.position();
        match p.advance()? {
            Tok::Macro(name) => {
                p.expect(Tok::Define)?;
                let body = p.disj()?;
                p.expect(Tok::Dot)?;
                g.macros.push(MacroDef {
                    name,
                    body,
                    line,
                    col,
                });
            }
            Tok::Ident(head) => {
                let (kind, n_vars) = match head.as_str() {
                    "binary_rule" => (DeclKind::Binary, 3),
                    "unary_rule" => (DeclKind::Unary, 2),
                    "root" => (DeclKind::Root, 1),
                    _ => {
                        return Err(ParseError {
                            line,
                            col,
                            message: format!(
                                "unknown declaration `{head}` (expected binary_rule, unary_rule, root or a macro)"
                            ),
                        });
                    }
                };
                p.expect(Tok::LParen)?;
                let name = if kind == DeclKind::Root {
                    String::new()
                } else {
                    let name = match p.advance()? {
                        Tok::Ident(s) | Tok::Str(s) => s,
                        _ => return Err(p.error("expected a rule name")),
                    };
                    // written bare in derivation trees, `(rule daughter ...)`
                    if name.is_empty()
                        || name.chars().any(|c| c.is_whitespace() || matches!(c, '(' | ')' | '"'))
                    {
                        return Err(p.error(format!(
                            "rule name {name:?}: not empty, and without spaces, parentheses or quotes"
                        )));
                    }
                    p.expect(Tok::Comma)?;
                    name
                };
                let mut params = Vec::new();
                for i in 0..n_vars {
                    if i > 0 {
                        p.expect(Tok::Comma)?;
                    }
                    match p.advance()? {
                        Tok::Var(v) => params.push(v),
                        _ => return Err(p.error("expected a variable")),
                    }
                }
                p.expect(Tok::RParen)?;
                p.expect(Tok::Define)?;
                let mut goals = vec![goal(&mut p)?];
                while *p.tok() == Tok::Comma {
                    p.advance()?;
                    goals.push(goal(&mut p)?);
                }
                p.expect(Tok::Dot)?;
                g.decls.push(Decl {
                    kind,
                    name,
                    params,
                    goals,
                    line,
                    col,
                });
            }
            _ => {
                return Err(ParseError {
                    line,
                    col,
                    message: "expected a declaration".into(),
                });
            }
        }
    }
    Ok(g)
}

fn goal(p: &mut Parser) -> Result<Goal, ParseError> {
    let lhs = p.disj()?;
    if *p.tok() == Tok::Eq {
        p.advance()?;
        let rhs = p.disj()?;
        return Ok(Goal::Eq(lhs, rhs));
    }
    match lhs.kind {
        TermKind::Call(name, mut args) if name == "append" && args.len() == 3 => {
            let c = args.pop().unwrap();
            let b = args.pop().unwrap();
            let a = args.pop().unwrap();
            Ok(Goal::Append(a, b, c))
        }
        TermKind::Call(name, args) => Err(ParseError {
            line: lhs.line,
            col: lhs.col,
            message: format!(
                "unknown relation `{name}/{}` (only append/3 is built in)",
                args.len()
            ),
        }),
        _ => Err(p.unexpected("`=`")),
    }
}
