//! Parser for type definition files.
//!
//! ```text
//! file     ::= { decl }
//! decl     ::= name "<-" "[" name { "," name } "]" [ "+" "[" feature { "," feature } "]" ] "."
//! feature  ::= FEAT "\" value
//! value    ::= name | "list" "(" name ")"
//! ```

use std::fmt;

use tfs_core::{TypeDecl, TypeError, TypeSystem, TypeSystemBuilder, ValueRef};

use crate::lexer::{ParseError, Parser, Tok};

impl Parser<'_> {
    fn decl(&mut self) -> Result<TypeDecl, ParseError> {
        let line = self.line;
        let name = self.ident("a type name")?;
        if name == "_" {
            // (`_` in a description is the anonymous variable)
            return Err(self.error("`_` is not a type name"));
        }
        self.expect(Tok::Arrow)?;
        self.expect(Tok::LBrack)?;
        let mut parents = vec![self.ident("a parent type name")?];
        while self.tok == Tok::Comma {
            self.advance()?;
            parents.push(self.ident("a parent type name")?);
        }
        self.expect(Tok::RBrack)?;
        let mut features = Vec::new();
        if self.tok == Tok::Plus {
            self.advance()?;
            self.expect(Tok::LBrack)?;
            loop {
                let feat = self.ident("a feature name")?;
                self.expect(Tok::Backslash)?;
                let value = self.ident("a value type")?;
                let value = if self.tok == Tok::LParen {
                    if value != "list" {
                        return Err(self.unexpected("`,` or `]` (only `list` takes an argument)"));
                    }
                    self.advance()?;
                    let elem = self.ident("an element type")?;
                    self.expect(Tok::RParen)?;
                    ValueRef::List(elem)
                } else {
                    ValueRef::Type(value)
                };
                features.push((feat, value));
                if self.tok != Tok::Comma {
                    break;
                }
                self.advance()?;
            }
            self.expect(Tok::RBrack)?;
        }
        self.expect(Tok::Dot)?;
        Ok(TypeDecl {
            name,
            parents,
            features,
            line,
        })
    }
}

/// Parses type declarations.
pub fn parse_type_decls(src: &str) -> Result<Vec<TypeDecl>, ParseError> {
    let mut p = Parser::new(src)?;
    let mut decls = Vec::new();
    while p.tok != Tok::Eof {
        decls.push(p.decl()?);
    }
    Ok(decls)
}

#[derive(Debug)]
pub enum LoadError {
    Parse(ParseError),
    Type(Vec<TypeError>),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Parse(e) => write!(f, "{e}"),
            LoadError::Type(errs) => {
                for (i, e) in errs.iter().enumerate() {
                    if i > 0 {
                        writeln!(f)?;
                    }
                    write!(f, "{e}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for LoadError {}

/// Parses type declarations and builds a checked type system.
pub fn load_type_system(src: &str) -> Result<TypeSystem, LoadError> {
    let decls = parse_type_decls(src).map_err(LoadError::Parse)?;
    let mut b = TypeSystemBuilder::new();
    b.extend(decls);
    b.build().map_err(LoadError::Type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_declarations() {
        let src = "% comment\n\
                   a <- [bot].\n\
                   /* block\n comment */ b <- [a, bot] + [F\\a, G\\list(a), H\\list].\n\
                   'quoted type' <- [b].";
        let decls = parse_type_decls(src).unwrap();
        assert_eq!(decls.len(), 3);
        assert_eq!(decls[1].name, "b");
        assert_eq!(decls[1].line, 4);
        assert_eq!(decls[1].parents, ["a", "bot"]);
        assert_eq!(
            decls[1].features,
            [
                ("F".to_string(), ValueRef::Type("a".into())),
                ("G".to_string(), ValueRef::List("a".into())),
                ("H".to_string(), ValueRef::Type("list".into())),
            ]
        );
        assert_eq!(decls[2].name, "quoted type");
    }

    #[test]
    fn reports_syntax_errors_with_position() {
        let err = parse_type_decls("a <- [bot].\nb <- bot.").unwrap_err();
        assert_eq!((err.line, err.col), (2, 6));
        assert!(err.message.contains("expected `[`"), "{}", err.message);

        let err = parse_type_decls("a <- [bot] + [F\\c(d)].").unwrap_err();
        assert!(err.message.contains("only `list`"), "{}", err.message);
    }

    #[test]
    fn load_reports_type_errors() {
        let err = load_type_system("a <- [b].").unwrap_err();
        assert!(matches!(err, LoadError::Type(_)));
        assert_eq!(
            err.to_string(),
            "line 1: undefined type `b` used in the definition of `a`"
        );
    }
}
