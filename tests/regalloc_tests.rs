use std::fs;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use cc16::backend::isel::select_func;
use cc16::backend::regalloc::allocate_registers;
use cc16::cli::{discover_as16, OptLevel};
use cc16::compile_str_to_asm;
use cc16::diag::{DiagBag, SourceMap};
use cc16::frontend::lexer::lex_tokens;
use cc16::frontend::parser::parse;
use cc16::frontend::sema::check;
use cc16::ir::lower::lower_unit;
use cc16::opt::optimize;
use cc16::pp::{PpConfig, Preprocessor};

fn assemble_with_as16(asm: &str, tag: &str) {
    let as16 = discover_as16(None).expect("local as16 1.1.0 must exist");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let s_path = format!("/tmp/cc16_test_{}_{}.s", tag, stamp);
    let o_path = format!("/tmp/cc16_test_{}_{}.o16", tag, stamp);
    fs::write(&s_path, asm).unwrap();
    let out = Command::new(&as16)
        .args(["-c", "-o", &o_path, &s_path])
        .output()
        .expect("failed to invoke as16");
    let _ = fs::remove_file(&s_path);
    let _ = fs::remove_file(&o_path);
    assert!(
        out.status.success(),
        "as16 failed on {}:\nstdout: {}\nstderr: {}\n--- ASM ---\n{}",
        tag,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
        asm
    );
}

#[test]
fn irc_spills_converge_under_high_register_pressure() {
    // 20 simultaneously live values across expressions forces IRC spills & reloads!
    let src = r#"
int pressure(int x) {
    int a0 = x + 1,  a1 = x + 2,  a2 = x + 3,  a3 = x + 4;
    int a4 = x + 5,  a5 = x + 6,  a6 = x + 7,  a7 = x + 8;
    int a8 = x + 9,  a9 = x + 10, a10 = x + 11, a11 = x + 12;
    int a12 = x + 13, a13 = x + 14, a14 = x + 15, a15 = x + 16;
    int a16 = x + 17, a17 = x + 18, a18 = x + 19, a19 = x + 20;
    return (a0 ^ a1) + (a2 ^ a3) + (a4 ^ a5) + (a6 ^ a7)
         + (a8 ^ a9) + (a10 ^ a11) + (a12 ^ a13) + (a14 ^ a15)
         + (a16 ^ a17) + (a18 ^ a19);
}
"#;
    let mut sm = SourceMap::new();
    let mut diags = DiagBag::new();
    let mut pp = Preprocessor::new(PpConfig::default(), &mut sm, &mut diags);
    let toks = lex_tokens(&pp.preprocess_str("p.c", src, None), &mut diags);
    let unit = check(&parse(&toks, &mut diags), &mut diags);
    let mut module = lower_unit(&unit);
    optimize(&mut module, OptLevel::O2);
    let mut mf = select_func(&module.funcs[0], ".Lp");
    allocate_registers(&mut mf);
    assert!(mf.num_spills > 0, "20 live values must trigger IRC spills");

    let (asm, _) = compile_str_to_asm("p.c", src, None, PpConfig::default(), OptLevel::O2).unwrap();
    assemble_with_as16(&asm, "pressure");
}

#[test]
fn irc_preserves_call_crossing_values_and_assembles() {
    let src = r#"
extern int ext(int a, int b);
int call_cross(int a, int b, int c) {
    int x = ext(a, b);
    int y = ext(b, c);
    return a + b + c + x + y;
}
"#;
    for lvl in [OptLevel::O0, OptLevel::O1, OptLevel::O2] {
        let (asm, _) = compile_str_to_asm("c.c", src, None, PpConfig::default(), lvl).unwrap();
        if lvl != OptLevel::O0 {
            assert!(
                asm.contains("push r8"),
                "call-crossing SSA values at {:?} should use callee-saved regs:\n{}",
                lvl,
                asm
            );
        } else {
            assert!(
                asm.contains(", rf"),
                "unpromoted -O0 locals should use v2.0 RF-relative loads/stores:\n{}",
                asm
            );
        }
        assemble_with_as16(&asm, "call_cross");
    }
}

#[test]
fn codegen_intrinsics_switch_bitfields_and_r_prefixed_names_assemble() {
    // Also tests `run` / `result` C symbols (must be `_run` / `_result`, avoiding as16 'r' bug!)
    let src = r#"
struct S { unsigned int a : 3; int b : 5; };
int result = 123;
int run(int k, int x, int y, const void *spr) {
    struct S s = { .a = 2, .b = -3 };
    __c16_cls();
    __c16_bgc(3);
    __c16_spr(4, 8);
    __c16_flip(1, 0);
    __c16_snc(1);
    __c16_pal(spr);
    if (__c16_drw(x, y, spr)) {
        __c16_snd1(50);
    }
    switch (k) {
        case 0: return s.a;
        case 1: return s.b;
        case 2: return result;
        case 3: return x + y;
        case 4: return x - y;
        default: return 0;
    }
}
"#;
    for lvl in [OptLevel::O0, OptLevel::O1, OptLevel::O2] {
        let (asm, _) = compile_str_to_asm("intr.c", src, None, PpConfig::default(), lvl).unwrap();
        assert!(asm.contains("_run:"));
        assert!(asm.contains("_result:"));
        assert!(!asm.contains("jmc "), "must never emit deprecated/broken jmc:\n{}", asm);
        assert!(!asm.contains("sal "), "must never emit unsupported sal:\n{}", asm);
        assemble_with_as16(&asm, "intrinsics");
    }
}
