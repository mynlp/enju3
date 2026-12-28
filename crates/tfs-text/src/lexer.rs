//! Tokenizer for the text format of types, feature structures and rules.
//!
//! Comments are `% ...` to the end of the line and `/* ... */`.

use std::fmt;

#[derive(Clone, PartialEq, Debug)]
pub enum Tok {
    /// Identifier or quoted atom (`'...'`, with `''` for a quote).
    Ident(String),
    /// Variable `$Name`.
    Var(String),
    /// String literal `"..."`.
    Str(String),
    /// Macro reference `@name`.
    Macro(String),
    Int(i64),
    Float(f64),
    Arrow,
    LBrack,
    RBrack,
    LParen,
    RParen,
    Comma,
    Plus,
    Backslash,
    Amp,
    Bar,
    Semi,
    /// `=`
    Eq,
    /// `:=`
    Define,
    Dot,
    Eof,
}

impl fmt::Display for Tok {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tok::Ident(s) => write!(f, "`{s}`"),
            Tok::Var(s) => write!(f, "`${s}`"),
            Tok::Str(s) => write!(f, "{s:?}"),
            Tok::Int(i) => write!(f, "`{i}`"),
            Tok::Float(x) => write!(f, "`{x:?}`"),
            Tok::Amp => f.write_str("`&`"),
            Tok::Bar => f.write_str("`|`"),
            Tok::Semi => f.write_str("`;`"),
            Tok::Eq => f.write_str("`=`"),
            Tok::Macro(s) => write!(f, "`@{s}`"),
            Tok::Define => f.write_str("`:=`"),
            Tok::Arrow => f.write_str("`<-`"),
            Tok::LBrack => f.write_str("`[`"),
            Tok::RBrack => f.write_str("`]`"),
            Tok::LParen => f.write_str("`(`"),
            Tok::RParen => f.write_str("`)`"),
            Tok::Comma => f.write_str("`,`"),
            Tok::Plus => f.write_str("`+`"),
            Tok::Backslash => f.write_str("`\\`"),
            Tok::Dot => f.write_str("`.`"),
            Tok::Eof => f.write_str("end of input"),
        }
    }
}

/// A syntax error with a 1-based source position.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ParseError {
    pub line: u32,
    pub col: u32,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.message)
    }
}

impl std::error::Error for ParseError {}

pub struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
    line: u32,
    line_start: usize,
}

impl<'a> Lexer<'a> {
    /// A lexer of `src` (without a byte order mark at the start).
    pub fn new(src: &'a str) -> Self {
        let src = src.strip_prefix('\u{feff}').unwrap_or(src);
        Lexer {
            src: src.as_bytes(),
            pos: 0,
            line: 1,
            line_start: 0,
        }
    }

    pub fn error(&self, line: u32, col: u32, message: impl Into<String>) -> ParseError {
        ParseError {
            line,
            col,
            message: message.into(),
        }
    }

    fn peek_byte(&self, off: usize) -> Option<u8> {
        self.src.get(self.pos + off).copied()
    }

    fn bump(&mut self) {
        if self.src[self.pos] == b'\n' {
            self.line += 1;
            self.line_start = self.pos + 1;
        }
        self.pos += 1;
    }

    fn skip_trivia(&mut self) -> Result<(), ParseError> {
        while let Some(c) = self.peek_byte(0) {
            match c {
                b' ' | b'\t' | b'\r' | b'\n' => self.bump(),
                b'%' => {
                    while self.peek_byte(0).is_some_and(|c| c != b'\n') {
                        self.bump();
                    }
                }
                b'/' if self.peek_byte(1) == Some(b'*') => {
                    let (line, col) = self.here();
                    self.bump();
                    self.bump();
                    loop {
                        match self.peek_byte(0) {
                            None => return Err(self.error(line, col, "unterminated comment")),
                            Some(b'*') if self.peek_byte(1) == Some(b'/') => {
                                self.bump();
                                self.bump();
                                break;
                            }
                            Some(_) => self.bump(),
                        }
                    }
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn skip_digits(&mut self) {
        while self.peek_byte(0).is_some_and(|c| c.is_ascii_digit()) {
            self.bump();
        }
    }

    fn here(&self) -> (u32, u32) {
        (self.line, (self.pos - self.line_start + 1) as u32)
    }

    /// Next token with its position.
    pub fn next_token(&mut self) -> Result<(Tok, u32, u32), ParseError> {
        self.skip_trivia()?;
        let (line, col) = self.here();
        let Some(c) = self.peek_byte(0) else {
            return Ok((Tok::Eof, line, col));
        };
        let single = match c {
            b'[' => Some(Tok::LBrack),
            b']' => Some(Tok::RBrack),
            b'(' => Some(Tok::LParen),
            b')' => Some(Tok::RParen),
            b',' => Some(Tok::Comma),
            b'+' => Some(Tok::Plus),
            b'\\' => Some(Tok::Backslash),
            b'.' => Some(Tok::Dot),
            b'&' => Some(Tok::Amp),
            b'|' => Some(Tok::Bar),
            b';' => Some(Tok::Semi),
            b'=' => Some(Tok::Eq),
            _ => None,
        };
        if let Some(tok) = single {
            self.bump();
            return Ok((tok, line, col));
        }
        if c == b':' && self.peek_byte(1) == Some(b'=') {
            self.bump();
            self.bump();
            return Ok((Tok::Define, line, col));
        }
        if c == b'<' && self.peek_byte(1) == Some(b'-') {
            self.bump();
            self.bump();
            return Ok((Tok::Arrow, line, col));
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = self.pos;
            while self
                .peek_byte(0)
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
            {
                self.bump();
            }
            let s = std::str::from_utf8(&self.src[start..self.pos]).unwrap();
            return Ok((Tok::Ident(s.to_string()), line, col));
        }
        if c.is_ascii_digit()
            || (c == b'-' && self.peek_byte(1).is_some_and(|d| d.is_ascii_digit()))
        {
            let start = self.pos;
            self.bump();
            self.skip_digits();
            let mut float = false;
            if self.peek_byte(0) == Some(b'.')
                && self.peek_byte(1).is_some_and(|d| d.is_ascii_digit())
            {
                float = true;
                self.bump();
                self.skip_digits();
            }
            if matches!(self.peek_byte(0), Some(b'e' | b'E')) {
                let digit_at = if matches!(self.peek_byte(1), Some(b'+' | b'-')) {
                    2
                } else {
                    1
                };
                if self.peek_byte(digit_at).is_some_and(|d| d.is_ascii_digit()) {
                    float = true;
                    for _ in 0..digit_at {
                        self.bump();
                    }
                    self.skip_digits();
                }
            }
            let s = std::str::from_utf8(&self.src[start..self.pos]).unwrap();
            let tok = if float {
                Tok::Float(
                    s.parse()
                        .map_err(|_| self.error(line, col, format!("invalid number: {s}")))?,
                )
            } else {
                Tok::Int(
                    s.parse()
                        .map_err(|_| self.error(line, col, format!("integer out of range: {s}")))?,
                )
            };
            return Ok((tok, line, col));
        }
        if c == b'@' {
            self.bump();
            let start = self.pos;
            while self
                .peek_byte(0)
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
            {
                self.bump();
            }
            if start == self.pos {
                return Err(self.error(line, col, "expected a macro name after `@`"));
            }
            let s = std::str::from_utf8(&self.src[start..self.pos]).unwrap();
            return Ok((Tok::Macro(s.to_string()), line, col));
        }
        if c == b'$' {
            self.bump();
            let start = self.pos;
            while self
                .peek_byte(0)
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
            {
                self.bump();
            }
            if start == self.pos {
                return Err(self.error(line, col, "expected a variable name after `$`"));
            }
            let s = std::str::from_utf8(&self.src[start..self.pos]).unwrap();
            return Ok((Tok::Var(s.to_string()), line, col));
        }
        if c == b'"' {
            self.bump();
            let mut buf = Vec::new();
            loop {
                match self.peek_byte(0) {
                    None | Some(b'\n') => return Err(self.error(line, col, "unterminated string")),
                    Some(b'"') => {
                        self.bump();
                        break;
                    }
                    Some(b'\\') => {
                        self.bump();
                        let e = match self.peek_byte(0) {
                            Some(b'n') => b'\n',
                            Some(b't') => b'\t',
                            Some(c @ (b'"' | b'\\')) => c,
                            _ => {
                                let (l, c) = self.here();
                                return Err(self.error(l, c, "invalid escape in string"));
                            }
                        };
                        buf.push(e);
                        self.bump();
                    }
                    Some(c) => {
                        buf.push(c);
                        self.bump();
                    }
                }
            }
            let s = String::from_utf8(buf)
                .map_err(|_| self.error(line, col, "invalid UTF-8 in string"))?;
            return Ok((Tok::Str(s), line, col));
        }
        if c == b'\'' {
            self.bump();
            let mut buf = Vec::new();
            loop {
                match self.peek_byte(0) {
                    None => return Err(self.error(line, col, "unterminated quoted atom")),
                    Some(b'\'') if self.peek_byte(1) == Some(b'\'') => {
                        buf.push(b'\'');
                        self.bump();
                        self.bump();
                    }
                    Some(b'\'') => {
                        self.bump();
                        break;
                    }
                    Some(c) => {
                        buf.push(c);
                        self.bump();
                    }
                }
            }
            let s = String::from_utf8(buf)
                .map_err(|_| self.error(line, col, "invalid UTF-8 in quoted atom"))?;
            return Ok((Tok::Ident(s), line, col));
        }
        let ch = std::str::from_utf8(&self.src[self.pos..])
            .ok()
            .and_then(|s| s.chars().next())
            .unwrap_or('?');
        Err(self.error(line, col, format!("unexpected character `{ch}`")))
    }
}

/// A parser's view of the tokens: the current token and its position.
/// The parsers of type declarations (typedef.rs) and of descriptions
/// (fs.rs) add their methods.
pub struct Parser<'a> {
    pub(crate) lex: Lexer<'a>,
    pub(crate) tok: Tok,
    pub(crate) line: u32,
    pub(crate) col: u32,
    /// Terms being parsed, one inside another, and their bound.
    pub(crate) depth: usize,
    pub(crate) max_depth: usize,
}

impl<'a> Parser<'a> {
    pub fn new(src: &'a str) -> Result<Self, ParseError> {
        let mut lex = Lexer::new(src);
        let (tok, line, col) = lex.next_token()?;
        Ok(Parser {
            lex,
            tok,
            line,
            col,
            depth: 0,
            max_depth: crate::fs::MAX_DEPTH,
        })
    }

    /// The current token.
    pub fn tok(&self) -> &Tok {
        &self.tok
    }

    /// Moves to the next token; returns the current one.
    pub fn advance(&mut self) -> Result<Tok, ParseError> {
        let (tok, line, col) = self.lex.next_token()?;
        self.line = line;
        self.col = col;
        Ok(std::mem::replace(&mut self.tok, tok))
    }

    pub fn unexpected(&self, expected: &str) -> ParseError {
        self.error(format!("expected {expected}, found {}", self.tok))
    }

    pub fn expect(&mut self, tok: Tok) -> Result<(), ParseError> {
        if self.tok == tok {
            self.advance()?;
            Ok(())
        } else {
            Err(self.unexpected(&tok.to_string()))
        }
    }

    /// An identifier (`what` names it in the error).
    pub fn ident(&mut self, what: &str) -> Result<String, ParseError> {
        match self.tok {
            Tok::Ident(_) => match self.advance()? {
                Tok::Ident(s) => Ok(s),
                _ => unreachable!(),
            },
            _ => Err(self.unexpected(what)),
        }
    }

    /// Position (line, column) of the current token.
    pub fn position(&self) -> (u32, u32) {
        (self.line, self.col)
    }

    /// An error at the current token.
    pub fn error(&self, message: impl Into<String>) -> ParseError {
        self.lex.error(self.line, self.col, message)
    }
}
