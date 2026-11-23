use crate::diag::{DiagBag, Span};
use crate::pp::lexer::{PpToken, PpTokenKind};

/// 64-bit signedness-aware preprocessor constant value (C99 6.10.1: intmax_t / uintmax_t).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PpVal {
    pub bits: u64,
    pub unsigned: bool,
}

impl PpVal {
    pub fn signed(v: i64) -> Self {
        Self {
            bits: v as u64,
            unsigned: false,
        }
    }

    pub fn unsigned(v: u64) -> Self {
        Self {
            bits: v,
            unsigned: true,
        }
    }

    pub fn is_truthy(self) -> bool {
        self.bits != 0
    }

    pub fn as_i64(self) -> i64 {
        self.bits as i64
    }
}

pub fn eval_pp_expr(tokens: &[PpToken], diags: &mut DiagBag, fallback_span: Span) -> bool {
    if tokens.is_empty() {
        diags.error(fallback_span, "expected expression in #if/#elif directive");
        return false;
    }
    let mut p = ExprParser {
        tokens,
        pos: 0,
        diags,
        fallback_span,
    };
    let val = p.parse_ternary(true);
    if p.pos < p.tokens.len() {
        p.diags.error(
            p.tokens[p.pos].span,
            format!("unexpected token '{}' in #if expression", p.tokens[p.pos].text),
        );
    }
    val.is_truthy()
}

struct ExprParser<'a> {
    tokens: &'a [PpToken],
    pos: usize,
    diags: &'a mut DiagBag,
    fallback_span: Span,
}

impl<'a> ExprParser<'a> {
    fn peek(&self) -> Option<&'a PpToken> {
        self.tokens.get(self.pos)
    }

    fn cur_span(&self) -> Span {
        self.peek().map(|t| t.span).unwrap_or(self.fallback_span)
    }

    fn eat_punct(&mut self, s: &str) -> bool {
        if self.peek().map_or(false, |t| t.is_punct(s)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_ternary(&mut self, eval: bool) -> PpVal {
        let cond = self.parse_log_or(eval);
        if self.eat_punct("?") {
            let take_then = eval && cond.is_truthy();
            let take_else = eval && !cond.is_truthy();
            let then_v = self.parse_ternary(take_then);
            if !self.eat_punct(":") {
                self.diags.error(self.cur_span(), "expected ':' in conditional #if expression");
                return then_v;
            }
            let else_v = self.parse_ternary(take_else);
            let res_unsigned = then_v.unsigned || else_v.unsigned;
            let bits = if cond.is_truthy() { then_v.bits } else { else_v.bits };
            PpVal {
                bits,
                unsigned: res_unsigned,
            }
        } else {
            cond
        }
    }

    fn parse_log_or(&mut self, eval: bool) -> PpVal {
        let mut lhs = self.parse_log_and(eval);
        while self.eat_punct("||") {
            let rhs = self.parse_log_and(eval && !lhs.is_truthy());
            lhs = PpVal::signed(if lhs.is_truthy() || rhs.is_truthy() { 1 } else { 0 });
        }
        lhs
    }

    fn parse_log_and(&mut self, eval: bool) -> PpVal {
        let mut lhs = self.parse_bit_or(eval);
        while self.eat_punct("&&") {
            let rhs = self.parse_bit_or(eval && lhs.is_truthy());
            lhs = PpVal::signed(if lhs.is_truthy() && rhs.is_truthy() { 1 } else { 0 });
        }
        lhs
    }

    fn parse_bit_or(&mut self, eval: bool) -> PpVal {
        let mut lhs = self.parse_bit_xor(eval);
        while self.eat_punct("|") {
            let rhs = self.parse_bit_xor(eval);
            lhs = PpVal {
                bits: lhs.bits | rhs.bits,
                unsigned: lhs.unsigned || rhs.unsigned,
            };
        }
        lhs
    }

    fn parse_bit_xor(&mut self, eval: bool) -> PpVal {
        let mut lhs = self.parse_bit_and(eval);
        while self.eat_punct("^") {
            let rhs = self.parse_bit_and(eval);
            lhs = PpVal {
                bits: lhs.bits ^ rhs.bits,
                unsigned: lhs.unsigned || rhs.unsigned,
            };
        }
        lhs
    }

    fn parse_bit_and(&mut self, eval: bool) -> PpVal {
        let mut lhs = self.parse_eq(eval);
        while self.eat_punct("&") {
            let rhs = self.parse_eq(eval);
            lhs = PpVal {
                bits: lhs.bits & rhs.bits,
                unsigned: lhs.unsigned || rhs.unsigned,
            };
        }
        lhs
    }

    fn parse_eq(&mut self, eval: bool) -> PpVal {
        let mut lhs = self.parse_rel(eval);
        loop {
            if self.eat_punct("==") {
                let rhs = self.parse_rel(eval);
                lhs = PpVal::signed(if lhs.bits == rhs.bits { 1 } else { 0 });
            } else if self.eat_punct("!=") {
                let rhs = self.parse_rel(eval);
                lhs = PpVal::signed(if lhs.bits != rhs.bits { 1 } else { 0 });
            } else {
                break;
            }
        }
        lhs
    }

    fn parse_rel(&mut self, eval: bool) -> PpVal {
        let mut lhs = self.parse_shift(eval);
        loop {
            let op = if self.eat_punct("<=") {
                "<="
            } else if self.eat_punct(">=") {
                ">="
            } else if self.eat_punct("<") {
                "<"
            } else if self.eat_punct(">") {
                ">"
            } else {
                break;
            };
            let rhs = self.parse_shift(eval);
            let unsigned = lhs.unsigned || rhs.unsigned;
            let res = if unsigned {
                match op {
                    "<" => lhs.bits < rhs.bits,
                    "<=" => lhs.bits <= rhs.bits,
                    ">" => lhs.bits > rhs.bits,
                    ">=" => lhs.bits >= rhs.bits,
                    _ => unreachable!(),
                }
            } else {
                match op {
                    "<" => lhs.as_i64() < rhs.as_i64(),
                    "<=" => lhs.as_i64() <= rhs.as_i64(),
                    ">" => lhs.as_i64() > rhs.as_i64(),
                    ">=" => lhs.as_i64() >= rhs.as_i64(),
                    _ => unreachable!(),
                }
            };
            lhs = PpVal::signed(if res { 1 } else { 0 });
        }
        lhs
    }

    fn parse_shift(&mut self, eval: bool) -> PpVal {
        let mut lhs = self.parse_add(eval);
        loop {
            if self.eat_punct("<<") {
                let rhs = self.parse_add(eval);
                let sh = (rhs.bits & 63) as u32;
                lhs = PpVal {
                    bits: lhs.bits.wrapping_shl(sh),
                    unsigned: lhs.unsigned,
                };
            } else if self.eat_punct(">>") {
                let rhs = self.parse_add(eval);
                let sh = (rhs.bits & 63) as u32;
                let bits = if lhs.unsigned {
                    lhs.bits.wrapping_shr(sh)
                } else {
                    lhs.as_i64().wrapping_shr(sh) as u64
                };
                lhs = PpVal {
                    bits,
                    unsigned: lhs.unsigned,
                };
            } else {
                break;
            }
        }
        lhs
    }

    fn parse_add(&mut self, eval: bool) -> PpVal {
        let mut lhs = self.parse_mul(eval);
        loop {
            if self.eat_punct("+") {
                let rhs = self.parse_mul(eval);
                lhs = PpVal {
                    bits: lhs.bits.wrapping_add(rhs.bits),
                    unsigned: lhs.unsigned || rhs.unsigned,
                };
            } else if self.eat_punct("-") {
                let rhs = self.parse_mul(eval);
                lhs = PpVal {
                    bits: lhs.bits.wrapping_sub(rhs.bits),
                    unsigned: lhs.unsigned || rhs.unsigned,
                };
            } else {
                break;
            }
        }
        lhs
    }

    fn parse_mul(&mut self, eval: bool) -> PpVal {
        let mut lhs = self.parse_unary(eval);
        loop {
            let op_span = self.cur_span();
            if self.eat_punct("*") {
                let rhs = self.parse_unary(eval);
                lhs = PpVal {
                    bits: lhs.bits.wrapping_mul(rhs.bits),
                    unsigned: lhs.unsigned || rhs.unsigned,
                };
            } else if self.eat_punct("/") {
                let rhs = self.parse_unary(eval);
                let unsigned = lhs.unsigned || rhs.unsigned;
                if eval && rhs.bits == 0 {
                    self.diags.error(op_span, "division by zero in #if expression");
                    lhs = PpVal { bits: 0, unsigned };
                } else if !eval || rhs.bits == 0 {
                    lhs = PpVal { bits: 0, unsigned };
                } else if unsigned {
                    lhs = PpVal::unsigned(lhs.bits / rhs.bits);
                } else {
                    lhs = PpVal::signed(lhs.as_i64().wrapping_div(rhs.as_i64()));
                }
            } else if self.eat_punct("%") {
                let rhs = self.parse_unary(eval);
                let unsigned = lhs.unsigned || rhs.unsigned;
                if eval && rhs.bits == 0 {
                    self.diags.error(op_span, "modulo by zero in #if expression");
                    lhs = PpVal { bits: 0, unsigned };
                } else if !eval || rhs.bits == 0 {
                    lhs = PpVal { bits: 0, unsigned };
                } else if unsigned {
                    lhs = PpVal::unsigned(lhs.bits % rhs.bits);
                } else {
                    lhs = PpVal::signed(lhs.as_i64().wrapping_rem(rhs.as_i64()));
                }
            } else {
                break;
            }
        }
        lhs
    }

    fn parse_unary(&mut self, eval: bool) -> PpVal {
        if self.eat_punct("+") {
            self.parse_unary(eval)
        } else if self.eat_punct("-") {
            let v = self.parse_unary(eval);
            PpVal {
                bits: v.bits.wrapping_neg(),
                unsigned: v.unsigned,
            }
        } else if self.eat_punct("~") {
            let v = self.parse_unary(eval);
            PpVal {
                bits: !v.bits,
                unsigned: v.unsigned,
            }
        } else if self.eat_punct("!") {
            let v = self.parse_unary(eval);
            PpVal::signed(if v.is_truthy() { 0 } else { 1 })
        } else {
            self.parse_primary(eval)
        }
    }

    fn parse_primary(&mut self, eval: bool) -> PpVal {
        if self.eat_punct("(") {
            let v = self.parse_ternary(eval);
            if !self.eat_punct(")") {
                self.diags.error(self.cur_span(), "expected ')' in #if expression");
            }
            return v;
        }
        let Some(tok) = self.peek().cloned() else {
            self.diags.error(self.fallback_span, "unexpected end of #if expression");
            return PpVal::signed(0);
        };
        self.pos += 1;
        match tok.kind {
            PpTokenKind::Number => parse_pp_int(&tok.text, tok.span, self.diags),
            PpTokenKind::CharLit => parse_pp_char(&tok.text, tok.span, self.diags),
            PpTokenKind::Ident => {
                // Any remaining unexpanded identifier in #if evaluates to 0 (C99 6.10.1p4)
                if tok.text == "true" {
                    PpVal::signed(1)
                } else {
                    PpVal::signed(0)
                }
            }
            _ => {
                self.diags.error(
                    tok.span,
                    format!("unexpected token '{}' in #if expression", tok.text),
                );
                PpVal::signed(0)
            }
        }
    }
}

pub fn parse_pp_int(text: &str, span: Span, diags: &mut DiagBag) -> PpVal {
    let mut s = text;
    let mut unsigned = false;
    loop {
        if let Some(rest) = s.strip_suffix(['u', 'U']) {
            unsigned = true;
            s = rest;
        } else if let Some(rest) = s.strip_suffix(['l', 'L']) {
            s = rest;
        } else {
            break;
        }
    }
    let (radix, digits) = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (16, hex)
    } else if let Some(bin) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        (2, bin)
    } else if s.starts_with('0') && s.len() > 1 {
        (8, &s[1..])
    } else {
        (10, s)
    };

    match u64::from_str_radix(digits, radix) {
        Ok(v) => {
            if !unsigned && v > i64::MAX as u64 {
                PpVal::unsigned(v)
            } else {
                PpVal { bits: v, unsigned }
            }
        }
        Err(_) => {
            diags.error(span, format!("invalid integer constant '{}' in #if", text));
            PpVal::signed(0)
        }
    }
}

pub fn parse_pp_char(text: &str, span: Span, diags: &mut DiagBag) -> PpVal {
    let inner = text
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .unwrap_or("");
    let bytes = inner.as_bytes();
    if bytes.is_empty() {
        diags.error(span, "empty character literal");
        return PpVal::signed(0);
    }
    let (val, _) = decode_char_escape(bytes, span, diags);
    PpVal::signed(val as i8 as i64)
}

pub fn decode_char_escape(bytes: &[u8], span: Span, diags: &mut DiagBag) -> (u8, usize) {
    if bytes[0] != b'\\' {
        return (bytes[0], 1);
    }
    if bytes.len() < 2 {
        diags.error(span, "incomplete escape sequence");
        return (0, 1);
    }
    match bytes[1] {
        b'n' => (b'\n', 2),
        b'r' => (b'\r', 2),
        b't' => (b'\t', 2),
        b'a' => (0x07, 2),
        b'b' => (0x08, 2),
        b'f' => (0x0c, 2),
        b'v' => (0x0b, 2),
        b'\\' => (b'\\', 2),
        b'\'' => (b'\'', 2),
        b'"' => (b'"', 2),
        b'?' => (b'?', 2),
        b'x' => {
            let mut i = 2;
            let mut v: u32 = 0;
            while i < bytes.len() {
                let d = match bytes[i] {
                    b'0'..=b'9' => (bytes[i] - b'0') as u32,
                    b'a'..=b'f' => (bytes[i] - b'a' + 10) as u32,
                    b'A'..=b'F' => (bytes[i] - b'A' + 10) as u32,
                    _ => break,
                };
                v = (v << 4) | d;
                i += 1;
            }
            if i == 2 {
                diags.error(span, "expected hex digits after '\\x'");
            }
            ((v & 0xff) as u8, i)
        }
        b'0'..=b'7' => {
            let mut i = 1;
            let mut v: u32 = 0;
            while i < bytes.len() && i < 4 && (b'0'..=b'7').contains(&bytes[i]) {
                v = (v << 3) | ((bytes[i] - b'0') as u32);
                i += 1;
            }
            ((v & 0xff) as u8, i)
        }
        other => {
            diags.warning(span, format!("unknown escape sequence '\\{}'", other as char));
            (other, 2)
        }
    }
}
