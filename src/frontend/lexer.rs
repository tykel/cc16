use crate::diag::{DiagBag, Span};
use crate::frontend::token::{IntBase, IntSuffix, Token, TokenKind};
use crate::pp::expr::decode_char_escape;
use crate::pp::lexer::{PpToken, PpTokenKind};

pub fn lex_tokens(pp_tokens: &[PpToken], diags: &mut DiagBag) -> Vec<Token> {
    let mut out = Vec::with_capacity(pp_tokens.len() + 1);
    let mut last_span = Span::DUMMY;

    let mut i = 0;
    while i < pp_tokens.len() {
        let pt = &pp_tokens[i];
        last_span = pt.span;
        match pt.kind {
            PpTokenKind::Newline => {
                i += 1;
            }
            PpTokenKind::Ident => {
                let kind = match pt.text.as_str() {
                    "auto" => TokenKind::Auto,
                    "_Bool" => TokenKind::Bool,
                    "break" => TokenKind::Break,
                    "case" => TokenKind::Case,
                    "char" => TokenKind::Char,
                    "const" => TokenKind::Const,
                    "continue" => TokenKind::Continue,
                    "default" => TokenKind::Default,
                    "do" => TokenKind::Do,
                    "double" => TokenKind::Double,
                    "else" => TokenKind::Else,
                    "enum" => TokenKind::Enum,
                    "extern" => TokenKind::Extern,
                    "float" => TokenKind::Float,
                    "for" => TokenKind::For,
                    "goto" => TokenKind::Goto,
                    "if" => TokenKind::If,
                    "inline" | "__inline" | "__inline__" => TokenKind::Inline,
                    "int" => TokenKind::Int,
                    "long" => TokenKind::Long,
                    "register" => TokenKind::Register,
                    "restrict" | "__restrict" | "__restrict__" => TokenKind::Restrict,
                    "return" => TokenKind::Return,
                    "short" => TokenKind::Short,
                    "signed" => TokenKind::Signed,
                    "sizeof" => TokenKind::Sizeof,
                    "static" => TokenKind::Static,
                    "struct" => TokenKind::Struct,
                    "switch" => TokenKind::Switch,
                    "typedef" => TokenKind::Typedef,
                    "union" => TokenKind::Union,
                    "unsigned" => TokenKind::Unsigned,
                    "void" => TokenKind::Void,
                    "volatile" => TokenKind::Volatile,
                    "while" => TokenKind::While,
                    "asm" | "__asm" | "__asm__" => TokenKind::Asm,
                    "__builtin_va_start" => TokenKind::BuiltinVaStart,
                    "__builtin_offsetof" => TokenKind::BuiltinOffsetof,
                    _ => TokenKind::Ident(pt.text.clone()),
                };
                out.push(Token::new(kind, pt.span));
                i += 1;
            }
            PpTokenKind::Number => {
                let kind = decode_number(&pt.text, pt.span, diags);
                out.push(Token::new(kind, pt.span));
                i += 1;
            }
            PpTokenKind::CharLit => {
                let val = decode_char_lit(&pt.text, pt.span, diags);
                out.push(Token::new(TokenKind::CharLit(val), pt.span));
                i += 1;
            }
            PpTokenKind::StringLit => {
                // C phase 6: concatenate adjacent string literals
                let mut bytes = Vec::new();
                let mut span = pt.span;
                while i < pp_tokens.len() && pp_tokens[i].kind == PpTokenKind::StringLit {
                    span = span.merge(pp_tokens[i].span);
                    decode_string_lit(&pp_tokens[i].text, pp_tokens[i].span, &mut bytes, diags);
                    i += 1;
                }
                out.push(Token::new(TokenKind::StringLit(bytes), span));
            }
            PpTokenKind::Punct => {
                let kind = match pt.text.as_str() {
                    "(" => TokenKind::LParen,
                    ")" => TokenKind::RParen,
                    "[" => TokenKind::LBracket,
                    "]" => TokenKind::RBracket,
                    "{" => TokenKind::LBrace,
                    "}" => TokenKind::RBrace,
                    "." => TokenKind::Dot,
                    "->" => TokenKind::Arrow,
                    "++" => TokenKind::PlusPlus,
                    "--" => TokenKind::MinusMinus,
                    "&" => TokenKind::Amp,
                    "*" => TokenKind::Star,
                    "+" => TokenKind::Plus,
                    "-" => TokenKind::Minus,
                    "~" => TokenKind::Tilde,
                    "!" => TokenKind::Bang,
                    "/" => TokenKind::Slash,
                    "%" => TokenKind::Percent,
                    "<<" => TokenKind::Shl,
                    ">>" => TokenKind::Shr,
                    "<" => TokenKind::Lt,
                    ">" => TokenKind::Gt,
                    "<=" => TokenKind::Le,
                    ">=" => TokenKind::Ge,
                    "==" => TokenKind::EqEq,
                    "!=" => TokenKind::BangEq,
                    "^" => TokenKind::Caret,
                    "|" => TokenKind::Pipe,
                    "&&" => TokenKind::AmpAmp,
                    "||" => TokenKind::PipePipe,
                    "?" => TokenKind::Question,
                    ":" => TokenKind::Colon,
                    ";" => TokenKind::Semi,
                    "..." => TokenKind::Ellipsis,
                    "=" => TokenKind::Eq,
                    "*=" => TokenKind::StarEq,
                    "/=" => TokenKind::SlashEq,
                    "%=" => TokenKind::PercentEq,
                    "+=" => TokenKind::PlusEq,
                    "-=" => TokenKind::MinusEq,
                    "<<=" => TokenKind::ShlEq,
                    ">>=" => TokenKind::ShrEq,
                    "&=" => TokenKind::AmpEq,
                    "^=" => TokenKind::CaretEq,
                    "|=" => TokenKind::PipeEq,
                    "," => TokenKind::Comma,
                    other => {
                        diags.error(pt.span, format!("unexpected token '{}'", other));
                        i += 1;
                        continue;
                    }
                };
                out.push(Token::new(kind, pt.span));
                i += 1;
            }
        }
    }

    out.push(Token::new(TokenKind::Eof, last_span));
    out
}

fn decode_number(text: &str, span: Span, diags: &mut DiagBag) -> TokenKind {
    // Detect floating-point literals
    let is_hex = text.starts_with("0x") || text.starts_with("0X");
    let is_float = text.contains('.')
        || (!is_hex && (text.contains('e') || text.contains('E')))
        || (is_hex && (text.contains('p') || text.contains('P')));
    if is_float {
        return TokenKind::FloatLit(text.to_string());
    }

    let mut s = text;
    let mut u_count = 0usize;
    let mut l_count = 0usize;
    while !s.is_empty() {
        let last = s.as_bytes()[s.len() - 1];
        if last == b'u' || last == b'U' {
            u_count += 1;
            s = &s[..s.len() - 1];
        } else if last == b'l' || last == b'L' {
            l_count += 1;
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    if u_count > 1 || l_count > 2 {
        diags.error(span, format!("invalid integer suffix in '{}'", text));
    }
    let suffix = match (u_count > 0, l_count) {
        (false, 0) => IntSuffix::None,
        (true, 0) => IntSuffix::U,
        (false, 1) => IntSuffix::L,
        (true, 1) => IntSuffix::UL,
        (false, _) => IntSuffix::LL,
        (true, _) => IntSuffix::ULL,
    };

    let (base, radix, digits) = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (IntBase::Hex, 16, hex)
    } else if let Some(bin) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        (IntBase::Bin, 2, bin)
    } else if s.starts_with('0') && s.len() > 1 {
        (IntBase::Oct, 8, &s[1..])
    } else {
        (IntBase::Dec, 10, s)
    };

    match u64::from_str_radix(digits, radix) {
        Ok(value) => TokenKind::IntLit {
            value,
            suffix,
            base,
        },
        Err(_) => {
            diags.error(span, format!("invalid integer literal '{}'", text));
            TokenKind::IntLit {
                value: 0,
                suffix,
                base,
            }
        }
    }
}

fn decode_char_lit(text: &str, span: Span, diags: &mut DiagBag) -> i16 {
    let inner = text
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .unwrap_or("");
    let bytes = inner.as_bytes();
    if bytes.is_empty() {
        diags.error(span, "empty character literal");
        return 0;
    }
    let (val, used) = decode_char_escape(bytes, span, diags);
    if used < bytes.len() {
        diags.warning(span, "multi-character character literal; using first character");
    }
    val as i8 as i16
}

fn decode_string_lit(text: &str, span: Span, out: &mut Vec<u8>, diags: &mut DiagBag) {
    let inner = text
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or("");
    let bytes = inner.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let (val, used) = decode_char_escape(&bytes[i..], span, diags);
        out.push(val);
        i += used.max(1);
    }
}
