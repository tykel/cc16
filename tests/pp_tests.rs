use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use cc16::diag::{DiagBag, SourceMap};
use cc16::pp::{render_tokens, PpConfig, Preprocessor};

fn preprocess(src: &str) -> (String, DiagBag, SourceMap) {
    let mut sm = SourceMap::new();
    let mut diags = DiagBag::new();
    let mut pp = Preprocessor::new(PpConfig::default(), &mut sm, &mut diags);
    let toks = pp.preprocess_str("test.c", src, None);
    (render_tokens(&toks), diags, sm)
}

#[test]
fn object_and_function_macros() {
    let (out, diags, _) = preprocess(
        r#"
#define A 10
#define ADD(x, y) ((x) + (y))
#define OBJ_PAREN (1 + 2)
int v = ADD(A, OBJ_PAREN);
"#,
    );
    assert!(!diags.has_errors());
    assert_eq!(out, "int v = ((10) + ((1 + 2)));");
}

#[test]
fn recursive_macro_hide_set() {
    let (out, diags, _) = preprocess(
        r#"
#define SELF SELF + 1
#define F(x) G(x)
#define G(x) F(x)
int a = SELF;
int b = F(42);
"#,
    );
    assert!(!diags.has_errors());
    assert_eq!(out, "int a = SELF + 1; int b = F(42);");
}

#[test]
fn stringize_and_token_paste() {
    let (out, diags, _) = preprocess(
        r#"
#define STR(x) #x
#define CAT(a, b) a ## b
const char *s = STR(hello   world);
int CAT(foo_, 123) = 7;
"#,
    );
    assert!(!diags.has_errors());
    assert_eq!(out, "const char *s = \"hello world\"; int foo_123 = 7;");
}

#[test]
fn variadic_and_gnu_comma_elision() {
    let (out, diags, _) = preprocess(
        r#"
#define LOG(fmt, ...) printf(fmt, ##__VA_ARGS__)
LOG("hi");
LOG("v=%d,%d", 1, 2);
"#,
    );
    assert!(!diags.has_errors());
    assert_eq!(out, "printf(\"hi\"); printf(\"v=%d,%d\", 1, 2);");
}

#[test]
fn sixty_four_bit_if_and_short_circuit() {
    let (out, diags, _) = preprocess(
        r#"
#if __STDC_VERSION__ >= 199901L && defined(__CHIP16__) && !defined(NOPE)
int ok = 1;
#else
int ok = 0;
#endif
#if 0 && (1 / 0)
int bad = 1;
#elif (1 ? 2 + 3 * 4 : 1 / 0) == 14
int good = 2;
#endif
#if 'A' == 65
int ch = 3;
#endif
"#,
    );
    assert!(!diags.has_errors(), "{}", out);
    assert_eq!(out, "int ok = 1; int good = 2; int ch = 3;");
}

#[test]
fn line_splicing_and_comments() {
    let (out, diags, _) = preprocess(
        "#define SUM(a, b) \\\n  ((a) + /* mid */ (b))\nint x = SUM(3, // eol\n4);\n",
    );
    assert!(!diags.has_errors());
    assert_eq!(out, "int x = ((3) + (4));");
}

#[test]
fn predefined_line_and_file() {
    let (out, diags, _) = preprocess("int l1 = __LINE__;\nint l2 = __LINE__;\nconst char *f = __FILE__;\n");
    assert!(!diags.has_errors());
    assert_eq!(out, "int l1 = 1; int l2 = 2; const char *f = \"test.c\";");
}

#[test]
fn nested_includes_and_pragma_once() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = PathBuf::from(format!("/tmp/cc16_pp_test_{}", stamp));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("once.h"), "#pragma once\nint x;\n").unwrap();
    fs::write(dir.join("wrap.h"), "#include \"once.h\"\n#include \"once.h\"\n").unwrap();
    fs::write(dir.join("main.c"), "#include \"wrap.h\"\n#include \"once.h\"\n").unwrap();

    let mut sm = SourceMap::new();
    let mut diags = DiagBag::new();
    let mut pp = Preprocessor::new(PpConfig::default(), &mut sm, &mut diags);
    let toks = pp.preprocess_file(&dir.join("main.c"));
    let _ = fs::remove_dir_all(&dir);

    assert!(!diags.has_errors());
    assert_eq!(render_tokens(&toks), "int x;");
}

#[test]
fn error_directive_and_macro_backtrace() {
    let (_, diags, sm) = preprocess("#if 1\n#error boom\n#endif\n");
    assert!(diags.has_errors());
    let rendered = diags.render_all(&sm);
    assert!(rendered.contains("test.c:2:1: error: #error boom"));
}
