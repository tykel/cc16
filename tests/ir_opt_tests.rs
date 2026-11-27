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

#[test]
fn sccp_constant_branch_cleans_reachable_pred_phi_edge() {
    // Regression: when SCCP folds `if (k)` in a reachable block to an unconditional
    // branch, the dropped edge must be stripped from the merge block's Phi so the
    // dead branch value (`b`) cannot overwrite the live value (`a`).
    let src = r#"
int pick_a(int a, int b) {
    int k = 1;
    int x = b;
    if (k) {
        x = a;
    }
    return x;
}
"#;
    for lvl in [OptLevel::O1, OptLevel::O2] {
        let m = compile_ir(src, lvl);
        let f = m.funcs.iter().find(|f| f.name == "_pick_a").unwrap();
        let param_a = f.params[0].val;
        assert_eq!(f.blocks.len(), 1, "should fold to single block:\n{}", format_module(&m));
        assert!(
            matches!(f.blocks[0].term, cc16::ir::Terminator::Ret(Some(v)) if v == param_a),
            "must return param `a` (%v{}), not `b`:\n{}",
            param_a.0,
            format_module(&m)
        );
    }
}

#[test]
fn licm_nested_loop_includes_inner_preheader_in_outer_body() {
    // Regression: when LICM inserts a preheader for an inner loop, outer loops must
    // see that preheader inside their body so outer-loop-variant values hoisted into
    // the inner preheader are NOT mistakenly treated as outer-loop-invariant!
    let src = r#"
int nested(int n, int m, int c) {
    int sum = 0;
    for (int i = 0; i < n; i++) {
        int t = 0;
        for (int j = 0; j < m; j++) {
            t = i * c;
            sum += t;
        }
        sum += t + 5;
    }
    return sum;
}
"#;
    for lvl in [OptLevel::O1, OptLevel::O2] {
        let _ = compile_ir(src, lvl);
    }
}

#[test]
fn fold_trivial_phis_preserves_mutual_phi_cycle() {
    use cc16::frontend::sema::Linkage;
    use cc16::ir::{BasicBlock, IrFunc, IrParam, IrType, PhiNode, Terminator};
    use cc16::opt::cfg::fold_trivial_phis;

    // Construct a 2-block loop with a mutual phi cycle (`v1 <-> v2`) feeding `b3`.
    let mut f = IrFunc {
        name: "_cyc".to_string(),
        ret_ty: IrType::I16,
        sret_size: None,
        sret_param: None,
        params: Vec::new(),
        is_variadic: false,
        linkage: Linkage::External,
        is_inline: false,
        allocas: Vec::new(),
        blocks: Vec::new(),
        value_types: Vec::new(),
    };
    let c = f.new_value(IrType::I16);
    f.params.push(IrParam {
        val: c,
        ty: IrType::I16,
        byval_size: None,
    });
    let b0 = f.new_block();
    let b1 = f.new_block();
    let b2 = f.new_block();
    let b3 = f.new_block();
    let v1 = f.new_value(IrType::I16);
    let v2 = f.new_value(IrType::I16);
    let v_out = f.new_value(IrType::I16);

    f.blocks = vec![
        BasicBlock {
            id: b0,
            phis: Vec::new(),
            insts: Vec::new(),
            term: Terminator::CondBr {
                cond: c,
                then_bb: b1,
                else_bb: b3,
            },
        },
        BasicBlock {
            id: b1,
            phis: vec![PhiNode {
                dst: v1,
                ty: IrType::I16,
                incoming: vec![(b0, v1), (b2, v2)],
            }],
            insts: Vec::new(),
            term: Terminator::Br(b2),
        },
        BasicBlock {
            id: b2,
            phis: vec![PhiNode {
                dst: v2,
                ty: IrType::I16,
                incoming: vec![(b1, v1)],
            }],
            insts: Vec::new(),
            term: Terminator::CondBr {
                cond: c,
                then_bb: b1,
                else_bb: b3,
            },
        },
        BasicBlock {
            id: b3,
            phis: vec![PhiNode {
                dst: v_out,
                ty: IrType::I16,
                incoming: vec![(b0, c), (b2, v2)],
            }],
            insts: Vec::new(),
            term: Terminator::Ret(Some(v_out)),
        },
    ];

    fold_trivial_phis(&mut f);
    // At least one of the cycle phis must survive so `b3`'s phi never references a deleted value!
    let surviving_defs: std::collections::HashSet<_> = f
        .blocks
        .iter()
        .flat_map(|b| b.phis.iter().map(|p| p.dst))
        .collect();
    for &(_, val) in &f.block(b3).phis[0].incoming {
        assert!(
            val == c || surviving_defs.contains(&val),
            "fold_trivial_phis deleted an entire phi cycle and left dangling %v{}",
            val.0
        );
    }
}

#[test]
fn replace_values_handles_chains_longer_than_64() {
    use cc16::frontend::sema::Linkage;
    use cc16::ir::{IrFunc, IrInst, IrParam, IrType, Terminator};
    use cc16::opt::cfg::replace_values;
    use std::collections::HashMap;

    let mut f = IrFunc {
        name: "_chain".to_string(),
        ret_ty: IrType::I16,
        sret_size: None,
        sret_param: None,
        params: Vec::new(),
        is_variadic: false,
        linkage: Linkage::External,
        is_inline: false,
        allocas: Vec::new(),
        blocks: Vec::new(),
        value_types: Vec::new(),
    };
    let root = f.new_value(IrType::I16);
    f.params.push(IrParam {
        val: root,
        ty: IrType::I16,
        byval_size: None,
    });
    let b0 = f.new_block();
    let mut repl = HashMap::new();
    let mut prev = root;
    for _ in 0..100 {
        let cur = f.new_value(IrType::I16);
        repl.insert(cur, prev);
        prev = cur;
    }
    f.block_mut(b0).insts.push(IrInst {
        dst: None,
        ty: IrType::Void,
        kind: InstKind::UnaryOp {
            op: cc16::ir::IrUnaryOp::Neg,
            val: prev,
        },
    });
    f.block_mut(b0).term = Terminator::Ret(Some(prev));

    replace_values(&mut f, &repl);
    assert!(
        matches!(f.block(b0).term, Terminator::Ret(Some(v)) if v == root),
        "100-hop replacement chain must resolve all the way to root"
    );
}

#[test]
fn gvn_does_not_forward_16bit_store_through_8bit_type() {
    use cc16::frontend::sema::Linkage;
    use cc16::ir::verify::verify_func;
    use cc16::ir::{IrFunc, IrInst, IrParam, IrType, Terminator};
    use cc16::opt::gvn::run_gvn;

    let mut f = IrFunc {
        name: "_gvn_trunc".to_string(),
        ret_ty: IrType::U8,
        sret_size: None,
        sret_param: None,
        params: Vec::new(),
        is_variadic: false,
        linkage: Linkage::External,
        is_inline: false,
        allocas: Vec::new(),
        blocks: Vec::new(),
        value_types: Vec::new(),
    };
    let ptr = f.new_value(IrType::Ptr);
    let wide = f.new_value(IrType::I16);
    f.params.push(IrParam {
        val: ptr,
        ty: IrType::Ptr,
        byval_size: None,
    });
    f.params.push(IrParam {
        val: wide,
        ty: IrType::I16,
        byval_size: None,
    });
    let b0 = f.new_block();
    let loaded = f.new_value(IrType::U8);
    f.block_mut(b0).insts.push(IrInst {
        dst: None,
        ty: IrType::Void,
        kind: InstKind::Store {
            ptr,
            val: wide,
            ty: IrType::U8,
            volatile: false,
        },
    });
    f.block_mut(b0).insts.push(IrInst {
        dst: Some(loaded),
        ty: IrType::U8,
        kind: InstKind::Load {
            ptr,
            ty: IrType::U8,
            volatile: false,
        },
    });
    f.block_mut(b0).term = Terminator::Ret(Some(loaded));

    verify_func(&f).unwrap();
    run_gvn(&mut f);
    verify_func(&f).unwrap();
    // Load must NOT be replaced by `wide` (I16), which would skip 8-bit truncation!
    assert!(
        matches!(f.block(b0).term, Terminator::Ret(Some(v)) if v == loaded),
        "GVN must not forward I16 store value to U8 load"
    );
}

#[test]
fn inline_non_returning_callee_verifies() {
    let src = r#"
static int spin_forever(void) {
    while (1) {}
}
int f(int c) {
    int x = 42;
    if (c) {
        x = spin_forever();
    }
    return x;
}
"#;
    for lvl in [OptLevel::O0, OptLevel::O1, OptLevel::O2] {
        let _ = compile_ir(src, lvl);
    }
}

#[test]
fn sccp_undef_branch_does_not_drop_reachable_edge() {
    use cc16::frontend::sema::Linkage;
    use cc16::ir::verify::verify_func;
    use cc16::ir::{IrFunc, IrInst, IrParam, IrType, PhiNode, Terminator};
    use cc16::opt::sccp::run_sccp;

    // bb0: %u = undef; condbr %c, bb_c, bb_u
    // bb_c: %k5 = const 5; br bb_merge
    // bb_u: condbr %u, bb_t, bb_f
    // bb_t: %k10 = const 10; br bb_merge
    // bb_f: %k20 = const 20; br bb_merge
    // bb_merge: %r = phi [bb_c: %k5], [bb_t: %k10], [bb_f: %k20]; ret %r
    // Because %u is Undef (runtime 0 -> bb_f), bb_merge must NOT fold %r to 5!
    let mut f = IrFunc {
        name: "_undef_br".to_string(),
        ret_ty: IrType::I16,
        sret_size: None,
        sret_param: None,
        params: Vec::new(),
        is_variadic: false,
        linkage: Linkage::External,
        is_inline: false,
        allocas: Vec::new(),
        blocks: Vec::new(),
        value_types: Vec::new(),
    };
    let c = f.new_value(IrType::I16);
    f.params.push(IrParam {
        val: c,
        ty: IrType::I16,
        byval_size: None,
    });
    let b0 = f.new_block();
    let bc = f.new_block();
    let bu = f.new_block();
    let bt = f.new_block();
    let bf = f.new_block();
    let bm = f.new_block();

    let u = f.new_value(IrType::I16);
    let k5 = f.new_value(IrType::I16);
    let k10 = f.new_value(IrType::I16);
    let k20 = f.new_value(IrType::I16);
    let r = f.new_value(IrType::I16);

    f.block_mut(b0).insts.push(IrInst {
        dst: Some(u),
        ty: IrType::I16,
        kind: InstKind::Undef,
    });
    f.block_mut(b0).term = Terminator::CondBr {
        cond: c,
        then_bb: bc,
        else_bb: bu,
    };
    f.block_mut(bc).insts.push(IrInst {
        dst: Some(k5),
        ty: IrType::I16,
        kind: InstKind::Const(5),
    });
    f.block_mut(bc).term = Terminator::Br(bm);
    f.block_mut(bu).term = Terminator::CondBr {
        cond: u,
        then_bb: bt,
        else_bb: bf,
    };
    f.block_mut(bt).insts.push(IrInst {
        dst: Some(k10),
        ty: IrType::I16,
        kind: InstKind::Const(10),
    });
    f.block_mut(bt).term = Terminator::Br(bm);
    f.block_mut(bf).insts.push(IrInst {
        dst: Some(k20),
        ty: IrType::I16,
        kind: InstKind::Const(20),
    });
    f.block_mut(bf).term = Terminator::Br(bm);
    f.block_mut(bm).phis.push(PhiNode {
        dst: r,
        ty: IrType::I16,
        incoming: vec![(bc, k5), (bt, k10), (bf, k20)],
    });
    f.block_mut(bm).term = Terminator::Ret(Some(r));

    verify_func(&f).unwrap();
    run_sccp(&mut f);
    verify_func(&f).unwrap();
    // `r` must remain a Phi (NOT folded to Const(5))!
    assert_eq!(
        f.block(bm).phis.len(),
        1,
        "SCCP must not ignore Undef branch successors and fold merge Phi to 5"
    );
}
