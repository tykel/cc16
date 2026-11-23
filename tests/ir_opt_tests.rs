use cc16::cli::OptLevel;
use cc16::diag::{DiagBag, SourceMap};
use cc16::frontend::lexer::lex_tokens;
use cc16::frontend::parser::parse;
use cc16::frontend::sema::check;
use cc16::ir::display::format_module;
use cc16::ir::lower::lower_unit;
use cc16::ir::verify::verify_module;
use cc16::ir::{InstKind, IrBinOp, IrModule};
use cc16::opt::optimize;
use cc16::pp::{PpConfig, Preprocessor};

fn compile_ir(src: &str, opt: OptLevel) -> IrModule {
    let mut sm = SourceMap::new();
    let mut diags = DiagBag::new();
    let mut pp = Preprocessor::new(PpConfig::default(), &mut sm, &mut diags);
    let pp_toks = pp.preprocess_str("test.c", src, None);
    let toks = lex_tokens(&pp_toks, &mut diags);
    let tu = parse(&toks, &mut diags);
    let unit = check(&tu, &mut diags);
    assert!(!diags.has_errors(), "{}", diags.render_all(&sm));
    let mut module = lower_unit(&unit);
    verify_module(&module).expect("initial lowered IR must verify");
    optimize(&mut module, opt);
    verify_module(&module).expect("optimized IR must verify");
    module
}

#[test]
fn mem2reg_and_sccp_fold_constant_branch_and_loop() {
    let m = compile_ir(
        r#"
int f(void) {
    int x = 10;
    int y = 20;
    if (x < y) {
        x = x + y;
    } else {
        x = 999;
    }
    return x;
}
"#,
        OptLevel::O2,
    );
    let dump = format_module(&m);
    assert!(dump.contains("const I16 30"), "{}", dump);
    assert!(!dump.contains("999"), "dead branch should be eliminated:\n{}", dump);
    assert!(!dump.contains("load"), "all locals should be promoted:\n{}", dump);
}

#[test]
fn sccp_power_of_two_unsigned_only() {
    let m = compile_ir(
        r#"
unsigned int udiv8(unsigned int x) { return x / 8; }
unsigned int umod8(unsigned int x) { return x % 8; }
int sdiv8(int x) { return x / 8; }
int mul4(int x) { return x * 4; }
"#,
        OptLevel::O2,
    );
    let has_op = |name: &str, target: IrBinOp| -> bool {
        let f = m.funcs.iter().find(|f| f.name == name).unwrap();
        f.blocks.iter().any(|b| {
            b.insts
                .iter()
                .any(|i| matches!(i.kind, InstKind::BinOp { op, .. } if op == target))
        })
    };
    assert!(has_op("_udiv8", IrBinOp::LShr));
    assert!(!has_op("_udiv8", IrBinOp::UDiv));
    assert!(has_op("_umod8", IrBinOp::And));
    assert!(!has_op("_umod8", IrBinOp::URem));
    // Signed division by 8 must NOT be turned into AShr!
    assert!(has_op("_sdiv8", IrBinOp::SDiv));
    assert!(has_op("_mul4", IrBinOp::Shl));
}

#[test]
fn gvn_eliminates_redundant_expr() {
    let m = compile_ir(
        r#"
int gvn_test(int a, int b) {
    int x = a + b;
    int y = b + a;
    return x * y;
}
"#,
        OptLevel::O2,
    );
    let f = &m.funcs[0];
    let add_count: usize = f
        .blocks
        .iter()
        .flat_map(|b| b.insts.iter())
        .filter(|i| matches!(i.kind, InstKind::BinOp { op: IrBinOp::Add, .. }))
        .count();
    assert_eq!(add_count, 1, "GVN should deduplicate a+b and b+a:\n{}", format_module(&m));
}

#[test]
fn licm_hoists_invariant_and_blocks_unsafe_div() {
    let m = compile_ir(
        r#"
int sum(int n, int a, int b) {
    int s = 0;
    for (int i = 0; i < n; i++) {
        int k = a * b;
        s += k + i;
    }
    return s;
}
int maybe_div(int n, int a, int b) {
    int s = 0;
    for (int i = 0; i < n; i++) {
        if (b != 0) s += a / b;
    }
    return s;
}
"#,
        OptLevel::O2,
    );
    // In `sum`, `a * b` should be hoisted out of the loop body into preheader
    let sum_f = m.funcs.iter().find(|f| f.name == "_sum").unwrap();
    let dom = cc16::ir::dom::DomInfo::compute(sum_f);
    let loops = dom.find_natural_loops();
    assert_eq!(loops.len(), 1);
    let mul_in_loop = loops[0].body.iter().any(|&b| {
        sum_f.block(b)
            .insts
            .iter()
            .any(|i| matches!(i.kind, InstKind::BinOp { op: IrBinOp::Mul, .. }))
    });
    assert!(!mul_in_loop, "a*b should be hoisted out of loop:\n{}", format_module(&m));

    // In `maybe_div`, `a / b` must NOT be hoisted out of the loop!
    let div_f = m.funcs.iter().find(|f| f.name == "_maybe_div").unwrap();
    let div_dom = cc16::ir::dom::DomInfo::compute(div_f);
    let div_loops = div_dom.find_natural_loops();
    assert_eq!(div_loops.len(), 1);
    let div_in_loop = div_loops[0].body.iter().any(|&b| {
        div_f.block(b)
            .insts
            .iter()
            .any(|i| matches!(i.kind, InstKind::BinOp { op: IrBinOp::SDiv, .. }))
    });
    assert!(div_in_loop, "unsafe a/b must stay inside loop:\n{}", format_module(&m));
}

#[test]
fn inlining_folds_small_helper() {
    let m = compile_ir(
        r#"
static int sq(int x) { return x * x; }
int main(void) { return sq(7); }
"#,
        OptLevel::O2,
    );
    let main_f = m.funcs.iter().find(|f| f.name == "_main").unwrap();
    let has_call = main_f
        .blocks
        .iter()
        .flat_map(|b| b.insts.iter())
        .any(|i| matches!(i.kind, InstKind::Call { .. }));
    assert!(!has_call, "sq should be inlined:\n{}", format_module(&m));
    let dump = format_module(&m);
    assert!(dump.contains("const I16 49"), "inlined sq(7) should fold to 49:\n{}", dump);
}

#[test]
fn uninitialized_local_and_self_loop_verify() {
    let _ = compile_ir(
        r#"
int uninit(int c) {
    int x;
    if (c) x = 5;
    if (c) return x;
    return 0;
}
int self_loop(int n) {
    int s = 0;
    do {
        s += n;
        n--;
    } while (n > 0);
    return s;
}
"#,
        OptLevel::O2,
    );
}

#[test]
fn bitfields_switch_and_varargs_verify_all_opt_levels() {
    let src = r#"
struct P {
    unsigned int a : 3;
    int b : 5;
};
int test_all(int k, ...) {
    struct P p = { .a = 5, .b = -3 };
    char *ap;
    __builtin_va_start(ap, k);
    switch (k) {
        case 0: return p.a;
        case 1: return p.b;
        default: return *(int *)ap;
    }
}
"#;
    for lvl in [OptLevel::O0, OptLevel::O1, OptLevel::O2] {
        let _ = compile_ir(src, lvl);
    }
}
