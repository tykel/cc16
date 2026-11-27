use cc16::diag::{DiagBag, SourceMap};
use cc16::frontend::ast::*;
use cc16::frontend::lexer::lex_tokens;
use cc16::frontend::parser::parse;
use cc16::frontend::sema::{check, GlobalInit, InitChunk, TypedUnit};
use cc16::pp::{PpConfig, Preprocessor};

fn parse_src(src: &str) -> (TranslationUnit, DiagBag, SourceMap) {
    let mut sm = SourceMap::new();
    let mut diags = DiagBag::new();
    let mut pp = Preprocessor::new(PpConfig::default(), &mut sm, &mut diags);
    let pp_toks = pp.preprocess_str("test.c", src, None);
    let toks = lex_tokens(&pp_toks, &mut diags);
    let tu = parse(&toks, &mut diags);
    (tu, diags, sm)
}

fn check_src(src: &str) -> (TypedUnit, DiagBag, SourceMap) {
    let (tu, mut diags, sm) = parse_src(src);
    let unit = check(&tu, &mut diags);
    (unit, diags, sm)
}

#[test]
fn complex_declarators() {
    let (tu, diags, sm) = parse_src(
        r#"
typedef unsigned short u16;
int (*fp)(int a, char *b);
int (*arr[4])(void);
int *p[3];
int printf(const char *fmt, ...);
"#,
    );
    assert!(!diags.has_errors(), "{}", diags.render_all(&sm));
    assert_eq!(tu.items.len(), 5);

    // `int (*fp)(int, char*)` => fp is Pointer to Func
    if let TopLevel::Decl(dg) = &tu.items[1] {
        let d = &dg.declarators[0].decl;
        assert_eq!(d.name.as_deref(), Some("fp"));
        assert!(matches!(d.derived[0], DerivedDecl::Pointer(_)));
        assert!(matches!(d.derived[1], DerivedDecl::Func { .. }));
    } else {
        panic!("expected decl");
    }

    // `int (*arr[4])(void)` => arr is Array(4) of Pointer to Func
    if let TopLevel::Decl(dg) = &tu.items[2] {
        let d = &dg.declarators[0].decl;
        assert_eq!(d.name.as_deref(), Some("arr"));
        assert!(matches!(d.derived[0], DerivedDecl::Array(Some(_), _)));
        assert!(matches!(d.derived[1], DerivedDecl::Pointer(_)));
        assert!(matches!(d.derived[2], DerivedDecl::Func { .. }));
    } else {
        panic!("expected decl");
    }

    // `int *p[3]` => p is Array(3) of Pointer
    if let TopLevel::Decl(dg) = &tu.items[3] {
        let d = &dg.declarators[0].decl;
        assert_eq!(d.name.as_deref(), Some("p"));
        assert!(matches!(d.derived[0], DerivedDecl::Array(Some(_), _)));
        assert!(matches!(d.derived[1], DerivedDecl::Pointer(_)));
    } else {
        panic!("expected decl");
    }
}

#[test]
fn typedef_shadowing_and_casts() {
    let (tu, diags, sm) = parse_src(
        r#"
typedef int T;
int f(T x) {
    T a = (T)x;
    {
        int T = 5;
        a = T * 2;
    }
    T b = a;
    return b;
}
"#,
    );
    assert!(!diags.has_errors(), "{}", diags.render_all(&sm));
    assert_eq!(tu.items.len(), 2);
}

#[test]
fn practical_c99_constructs() {
    let (tu, diags, sm) = parse_src(
        r#"
struct Bits {
    unsigned int a : 3;
    int b : 5;
    int : 0;
    unsigned char c;
};
enum Color { RED = 1, GREEN, BLUE, };
int main(void) {
    struct Bits s = { .a = 2, .c = 9, };
    int arr[4] = { [2] = 10, [0] = 5 };
    for (int i = 0; i < 4; i++) {
        arr[i] += (struct Bits){ .a = 1 }.a;
    }
    int off = __builtin_offsetof(struct Bits, c);
    __asm__("vblnk");
    return off + s.c;
}
"#,
    );
    assert!(!diags.has_errors(), "{}", diags.render_all(&sm));
    assert_eq!(tu.items.len(), 3);
}

#[test]
fn string_concat_and_escapes() {
    let (tu, diags, sm) = parse_src(r#"const char *s = "hi\n" "world\x21\0";"#);
    assert!(!diags.has_errors(), "{}", diags.render_all(&sm));
    if let TopLevel::Decl(dg) = &tu.items[0] {
        if let Some(Init::Expr(e)) = &dg.declarators[0].init {
            if let ExprKind::StringLit(bytes) = &e.kind {
                assert_eq!(bytes, b"hi\nworld!\0");
                return;
            }
        }
    }
    panic!("expected concatenated string literal");
}

#[test]
fn sema_struct_bitfield_layout_and_offsetof() {
    let (unit, diags, sm) = check_src(
        r#"
struct Packed {
    unsigned char a : 3;
    unsigned char b : 5;
    int x;
    unsigned int flags : 4;
    int : 0;
    char tail;
};
int sz = sizeof(struct Packed);
int off_x = __builtin_offsetof(struct Packed, x);
int off_tail = __builtin_offsetof(struct Packed, tail);
"#,
    );
    assert!(!diags.has_errors(), "{}", diags.render_all(&sm));
    // Layout: a+b in 1 byte @0, pad 1 byte, x @2 (2 bytes), flags in 2-byte unit @4, tail @6, pad to 8!
    let get_g16 = |name: &str| -> u16 {
        let g = unit
            .globals
            .iter()
            .find(|g| g.asm_name == name)
            .expect(name);
        match &g.init {
            GlobalInit::Data(chunks) => match &chunks[0] {
                InitChunk::Bytes(b) => u16::from_le_bytes([b[0], b[1]]),
                _ => panic!("expected bytes"),
            },
            GlobalInit::Zero(_) => 0,
        }
    };
    assert_eq!(get_g16("_sz"), 8);
    assert_eq!(get_g16("_off_x"), 2);
    assert_eq!(get_g16("_off_tail"), 6);
}

#[test]
fn sema_tentative_defs_and_block_statics() {
    let (unit, diags, sm) = check_src(
        r#"
extern int g;
int g;
int g = 42;
int f1(void) { static int x = 1; return x; }
int f2(void) { static int x = 2; return x; }
"#,
    );
    assert!(!diags.has_errors(), "{}", diags.render_all(&sm));
    // `_g` merged into one global, plus two distinct `.S0_x` and `.S1_x`!
    let g_count = unit.globals.iter().filter(|g| g.asm_name == "_g").count();
    assert_eq!(g_count, 1);
    let statics: Vec<_> = unit
        .globals
        .iter()
        .filter(|g| g.asm_name.ends_with("_x"))
        .map(|g| g.asm_name.as_str())
        .collect();
    assert_eq!(statics.len(), 2);
    assert_ne!(statics[0], statics[1]);
}

#[test]
fn sema_rejects_unsupported_v1_types_and_bad_bitfields() {
    let (_, d1, _) = check_src("long x = 1;");
    assert!(d1.has_errors());

    let (_, d2, _) = check_src("float f = 1.5;");
    assert!(d2.has_errors());

    let (_, d3, _) = check_src("struct S { int a : 3; }; int f(struct S *s) { return (int)&s->a; }");
    assert!(d3.has_errors());

    let (_, d4, _) = check_src("void f(void) { __c16_bgc(16); }");
    assert!(d4.has_errors());

    let (_, d5, _) = check_src("void f(void) { __c16_snc(4); }");
    assert!(d5.has_errors());
}

#[test]
fn sema_unsigned_literal_promotion_and_intrinsics() {
    let (_, diags, sm) = check_src(
        r#"
unsigned int big = 40000;
int neg = (-32767 - 1);
int draw_it(int x, int y, const void *spr, int w, int h, int c, int ch, int ms) {
    __c16_cls();
    __c16_bgc(3);
    __c16_bgc(c);
    __c16_spr(4, 8);
    __c16_spr(w, h);
    __c16_flip(1, 0);
    __c16_flip(x < 0, y < 0);
    __c16_snc(2);
    __c16_snc(ch);
    __c16_snd0c();
    __c16_snp(440, 100);
    __c16_snp(440, ms);
    __c16_sng(0x12, 0xf284);
    __c16_sng(c, ms);
    unsigned int r = __c16_rnd(100) + __c16_rnd(w);
    return __c16_drw(x, y, spr) + __c16_rect(x, y, c) + (int)r;
}
"#,
    );
    assert!(!diags.has_errors(), "{}", diags.render_all(&sm));
}
