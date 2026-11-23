use std::collections::BTreeSet;

use crate::diag::{DiagBag, FileId, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PpTokenKind {
    Ident,
    Number,
    StringLit,
    CharLit,
    Punct,
    Newline,
}

#[derive(Debug, Clone)]
pub struct PpToken {
    pub kind: PpTokenKind,
    pub text: String,
    pub span: Span,
    pub leading_space: bool,
    pub at_bol: bool,
    pub hide_set: BTreeSet<String>,
}

impl PpToken {
    pub fn new(
        kind: PpTokenKind,
        text: impl Into<String>,
        span: Span,
        leading_space: bool,
        at_bol: bool,
    ) -> Self {
        Self {
            kind,
            text: text.into(),
            span,
            leading_space,
            at_bol,
            hide_set: BTreeSet::new(),
        }
    }

    pub fn is_punct(&self, s: &str) -> bool {
        self.kind == PpTokenKind::Punct && self.text == s
    }

    pub fn is_ident(&self, s: &str) -> bool {
        self.kind == PpTokenKind::Ident && self.text == s
    }
}

/// Phase 1-3 character stream handling `\\\n` and `\\\r\n` line splicing while
/// tracking original byte offsets in the source file.
struct Scanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Scanner<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_line_splices(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos] == b'\\' {
            if self.pos + 1 < self.bytes.len() && self.bytes[self.pos + 1] == b'\n' {
                self.pos += 2;
            } else if self.pos + 2 < self.bytes.len()
                && self.bytes[self.pos + 1] == b'\r'
                && self.bytes[self.pos + 2] == b'\n'
            {
                self.pos += 3;
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_line_splices();
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        let mut p = self.pos;
        let mut rem = offset;
        loop {
            while p < self.bytes.len() && self.bytes[p] == b'\\' {
                if p + 1 < self.bytes.len() && self.bytes[p + 1] == b'\n' {
                    p += 2;
                } else if p + 2 < self.bytes.len()
                    && self.bytes[p + 1] == b'\r'
                    && self.bytes[p + 2] == b'\n'
                {
                    p += 3;
                } else {
                    break;
                }
            }
            if p >= self.bytes.len() {
                return None;
            }
            if rem == 0 {
                return Some(self.bytes[p]);
            }
            p += 1;
            rem -= 1;
        }
    }

    fn bump(&mut self) -> Option<u8> {
        self.skip_line_splices();
        let b = self.bytes.get(self.pos).copied()?;
        self.pos += 1;
        Some(b)
    }

    fn cur_pos(&mut self) -> u32 {
        self.skip_line_splices();
        self.pos as u32
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn lex_pp(src: &str, file: FileId, diags: &mut DiagBag) -> Vec<PpToken> {
    let mut sc = Scanner::new(src);
    let mut out = Vec::new();
    let mut at_bol = true;
    let mut leading_space = false;

    while let Some(b) = sc.peek() {
        match b {
            b' ' | b'\t' | b'\x0b' | b'\x0c' | b'\r' => {
                sc.bump();
                leading_space = true;
            }
            b'\n' => {
                let start = sc.cur_pos();
                sc.bump();
                let end = sc.pos as u32;
                out.push(PpToken::new(
                    PpTokenKind::Newline,
                    "\n",
                    Span::new(file, start, end),
                    false,
                    at_bol,
                ));
                at_bol = true;
                leading_space = false;
            }
            b'/' if sc.peek_at(1) == Some(b'/') => {
                sc.bump();
                sc.bump();
                while let Some(c) = sc.peek() {
                    if c == b'\n' {
                        break;
                    }
                    sc.bump();
                }
                leading_space = true;
            }
            b'/' if sc.peek_at(1) == Some(b'*') => {
                let start = sc.cur_pos();
                sc.bump();
                sc.bump();
                let mut closed = false;
                while let Some(c) = sc.bump() {
                    if c == b'*' && sc.peek() == Some(b'/') {
                        sc.bump();
                        closed = true;
                        break;
                    }
                }
                if !closed {
                    diags.error(Span::new(file, start, sc.pos as u32), "unterminated block comment");
                }
                leading_space = true;
            }
            b'"' | b'\'' => {
                let quote = b;
                let start = sc.cur_pos();
                let mut text = String::new();
                text.push(sc.bump().unwrap() as char);
                let mut closed = false;
                while let Some(c) = sc.peek() {
                    if c == b'\n' {
                        break;
                    }
                    sc.bump();
                    text.push(c as char);
                    if c == b'\\' {
                        if let Some(esc) = sc.peek() {
                            if esc != b'\n' {
                                sc.bump();
                                text.push(esc as char);
                            }
                        }
                    } else if c == quote {
                        closed = true;
                        break;
                    }
                }
                let end = sc.pos as u32;
                if !closed {
                    diags.error(
                        Span::new(file, start, end),
                        if quote == b'"' {
                            "unterminated string literal"
                        } else {
                            "unterminated character literal"
                        },
                    );
                }
                let kind = if quote == b'"' {
                    PpTokenKind::StringLit
                } else {
                    PpTokenKind::CharLit
                };
                out.push(PpToken::new(
                    kind,
                    text,
                    Span::new(file, start, end),
                    leading_space,
                    at_bol,
                ));
                at_bol = false;
                leading_space = false;
            }
            c if is_ident_start(c) => {
                let start = sc.cur_pos();
                let mut text = String::new();
                while let Some(ch) = sc.peek() {
                    if is_ident_cont(ch) {
                        text.push(sc.bump().unwrap() as char);
                    } else {
                        break;
                    }
                }
                let end = sc.pos as u32;
                out.push(PpToken::new(
                    PpTokenKind::Ident,
                    text,
                    Span::new(file, start, end),
                    leading_space,
                    at_bol,
                ));
                at_bol = false;
                leading_space = false;
            }
            c if c.is_ascii_digit()
                || (c == b'.' && sc.peek_at(1).map_or(false, |n| n.is_ascii_digit())) =>
            {
                let start = sc.cur_pos();
                let mut text = String::new();
                text.push(sc.bump().unwrap() as char);
                while let Some(ch) = sc.peek() {
                    if matches!(ch, b'e' | b'E' | b'p' | b'P')
                        && matches!(sc.peek_at(1), Some(b'+' | b'-'))
                    {
                        text.push(sc.bump().unwrap() as char);
                        text.push(sc.bump().unwrap() as char);
                    } else if ch.is_ascii_alphanumeric() || ch == b'_' || ch == b'.' {
                        text.push(sc.bump().unwrap() as char);
                    } else {
                        break;
                    }
                }
                let end = sc.pos as u32;
                out.push(PpToken::new(
                    PpTokenKind::Number,
                    text,
                    Span::new(file, start, end),
                    leading_space,
                    at_bol,
                ));
                at_bol = false;
                leading_space = false;
            }
            _ => {
                let start = sc.cur_pos();
                let b0 = b;
                let b1 = sc.peek_at(1);
                let b2 = sc.peek_at(2);
                let n = match (b0, b1, b2) {
                    (b'.', Some(b'.'), Some(b'.'))
                    | (b'<', Some(b'<'), Some(b'='))
                    | (b'>', Some(b'>'), Some(b'=')) => 3,
                    (b'#', Some(b'#'), _)
                    | (b'<', Some(b'='), _)
                    | (b'>', Some(b'='), _)
                    | (b'=', Some(b'='), _)
                    | (b'!', Some(b'='), _)
                    | (b'&', Some(b'&'), _)
                    | (b'|', Some(b'|'), _)
                    | (b'+', Some(b'+'), _)
                    | (b'-', Some(b'-'), _)
                    | (b'-', Some(b'>'), _)
                    | (b'<', Some(b'<'), _)
                    | (b'>', Some(b'>'), _)
                    | (b'+', Some(b'='), _)
                    | (b'-', Some(b'='), _)
                    | (b'*', Some(b'='), _)
                    | (b'/', Some(b'='), _)
                    | (b'%', Some(b'='), _)
                    | (b'&', Some(b'='), _)
                    | (b'|', Some(b'='), _)
                    | (b'^', Some(b'='), _) => 2,
                    _ => 1,
                };
                let mut text = String::with_capacity(n);
                for _ in 0..n {
                    text.push(sc.bump().unwrap() as char);
                }
                let end = sc.pos as u32;
                out.push(PpToken::new(
                    PpTokenKind::Punct,
                    text,
                    Span::new(file, start, end),
                    leading_space,
                    at_bol,
                ));
                at_bol = false;
                leading_space = false;
            }
        }
    }

    out
}
