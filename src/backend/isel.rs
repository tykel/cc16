use std::collections::{HashMap, HashSet};

use crate::backend::mir::*;
use crate::frontend::sema::C16Intrinsic;
use crate::frontend::types::align_up;
use crate::ir::dom::DomInfo;
use crate::ir::*;

struct AddrContext<'a> {
    val_reg: &'a HashMap<ValueId, Reg>,
    const_vals: &'a HashMap<ValueId, u16>,
    global_syms: &'a HashMap<ValueId, String>,
    stack_addrs: &'a HashMap<ValueId, AllocaId>,
    add_const: &'a HashMap<ValueId, (ValueId, u16)>,
    non_mem_uses: &'a HashSet<ValueId>,
}

enum AddrTarget {
    Abs(u16),
    Sym(String),
    Frame(SlotRef, u16),
    RegOff(Reg, u16),
}

impl<'a> AddrContext<'a> {
    fn resolve(&self, ptr: ValueId) -> AddrTarget {
        let mut cur = ptr;
        let mut off: u16 = 0;
        let mut hops = 0usize;
        // Walk pointer + constant offset chains (bounded for safety)
        while hops < 16 {
            if let Some(&(base, delta)) = self.add_const.get(&cur) {
                // Only fold through `cur` if `cur` isn't also needed as a non-address value,
                // OR if the chain bottoms out in a zero-register Frame/Abs base.
                cur = base;
                off = off.wrapping_add(delta);
                hops += 1;
            } else {
                break;
            }
        }

        if let Some(&aid) = self.stack_addrs.get(&cur) {
            return AddrTarget::Frame(SlotRef::Local(aid), off);
        }
        if let Some(&c) = self.const_vals.get(&cur) {
            return AddrTarget::Abs(c.wrapping_add(off));
        }
        if off == 0 {
            if let Some(sym) = self.global_syms.get(&cur) {
                return AddrTarget::Sym(sym.clone());
            }
        }

        // For register+displacement, only fold if `ptr` itself isn't already needed for
        // non-memory uses (avoiding extending both `base` and `ptr` live ranges).
        if hops > 0 && !self.non_mem_uses.contains(&ptr) {
            return AddrTarget::RegOff(self.val_reg[&cur], off);
        }
        AddrTarget::RegOff(self.val_reg[&ptr], 0)
    }
}

/// Lowers an SSA `IrFunc` (after critical-edge splitting) to Chip16 v2.0 `MFunc`.
pub fn select_func(func: &IrFunc, label_prefix: &str) -> MFunc {
    let dom = DomInfo::compute(func);
    let loop_depth_map = dom.loop_depths();

    let mut mfunc = MFunc {
        name: func.name.clone(),
        linkage: func.linkage,
        blocks: Vec::with_capacity(func.blocks.len()),
        num_vregs: 0,
        unspillable: Vec::new(),
        allocas: func
            .allocas
            .iter()
            .map(|a| (a.id, a.size, a.align))
            .collect(),
        num_spills: 0,
        max_outgoing_bytes: 0,
        incoming_fixed_stack_bytes: 0,
        used_callee_saved: Vec::new(),
        jump_tables: Vec::new(),
        loop_depths: func
            .blocks
            .iter()
            .map(|b| loop_depth_map.get(&b.id).copied().unwrap_or(0))
            .collect(),
    };

    // Map every SSA ValueId to a MachIR VReg
    let mut val_reg: HashMap<ValueId, Reg> = HashMap::new();
    for v_idx in 0..func.value_types.len() {
        let r = mfunc.new_vreg();
        val_reg.insert(ValueId(v_idx as u32), r);
    }

    // Pass 1: Identify constants, direct symbols, stack allocas, and use counts
    let mut const_vals: HashMap<ValueId, u16> = HashMap::new();
    let mut global_syms: HashMap<ValueId, String> = HashMap::new();
    let mut stack_addrs: HashMap<ValueId, AllocaId> = HashMap::new();
    let mut use_counts: HashMap<ValueId, usize> = HashMap::new();
    for bb in &func.blocks {
        for phi in &bb.phis {
            for &(_, v) in &phi.incoming {
                *use_counts.entry(v).or_insert(0) += 1;
            }
        }
        for inst in &bb.insts {
            if let Some(d) = inst.dst {
                match &inst.kind {
                    InstKind::Const(c) => {
                        const_vals.insert(d, *c);
                    }
                    InstKind::GlobalAddr(s) => {
                        global_syms.insert(d, s.clone());
                    }
                    InstKind::StackAddr(aid) => {
                        stack_addrs.insert(d, *aid);
                    }
                    _ => {}
                }
            }
            inst.for_each_use(|u| *use_counts.entry(u).or_insert(0) += 1);
        }
        bb.term
            .for_each_use(|u| *use_counts.entry(u).or_insert(0) += 1);
    }

    // Pass 2: Identify `base + const` / `base - const` chains and non-memory uses
    let mut add_const: HashMap<ValueId, (ValueId, u16)> = HashMap::new();
    for bb in &func.blocks {
        for inst in &bb.insts {
            if let Some(d) = inst.dst {
                if let InstKind::BinOp { op, lhs, rhs } = inst.kind {
                    match op {
                        IrBinOp::Add => {
                            if let Some(&c) = const_vals.get(&rhs) {
                                add_const.insert(d, (lhs, c));
                            } else if let Some(&c) = const_vals.get(&lhs) {
                                add_const.insert(d, (rhs, c));
                            }
                        }
                        IrBinOp::Sub => {
                            if let Some(&c) = const_vals.get(&rhs) {
                                add_const.insert(d, (lhs, 0u16.wrapping_sub(c)));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    let mut non_mem_uses: HashSet<ValueId> = HashSet::new();
    for bb in &func.blocks {
        for phi in &bb.phis {
            for &(_, v) in &phi.incoming {
                non_mem_uses.insert(v);
            }
        }
        for inst in &bb.insts {
            match &inst.kind {
                InstKind::Load { .. } => {}
                InstKind::Store { val, .. } => {
                    non_mem_uses.insert(*val);
                }
                InstKind::BinOp { .. }
                    if inst.dst.map(|d| add_const.contains_key(&d)).unwrap_or(false) => {}
                _ => {
                    inst.for_each_use(|u| {
                        non_mem_uses.insert(u);
                    });
                }
            }
        }
        bb.term.for_each_use(|u| {
            non_mem_uses.insert(u);
        });
    }

    let addr_ctx = AddrContext {
        val_reg: &val_reg,
        const_vals: &const_vals,
        global_syms: &global_syms,
        stack_addrs: &stack_addrs,
        add_const: &add_const,
        non_mem_uses: &non_mem_uses,
    };

    // Create all MBlocks upfront
    for bb in &func.blocks {
        mfunc.blocks.push(MBlock {
            id: bb.id.0 as usize,
            label: format!("{}_b{}", label_prefix, bb.id.0),
            insts: Vec::new(),
            term: MTerm::Unreachable,
        });
    }

    // Lower incoming ABI parameters in entry block bb0
    {
        let mut next_arg_reg: u8 = 0;
        let mut incoming_off: u16 = 0;
        let mut entry_insts = Vec::new();

        if let Some(sp) = func.sret_param {
            entry_insts.push(MInst::Mov {
                dst: val_reg[&sp],
                src: Reg::Phys(0),
            });
            next_arg_reg = 1;
        }

        for p in &func.params {
            let dst = val_reg[&p.val];
            if let Some(sz) = p.byval_size {
                // >2-byte struct passed inline on caller's outgoing RF stack (2-byte aligned)
                entry_insts.push(MInst::FrameAddr {
                    dst,
                    slot: SlotRef::Incoming(incoming_off),
                });
                incoming_off += align_up(sz, 2);
            } else if next_arg_reg < 4 {
                entry_insts.push(MInst::Mov {
                    dst,
                    src: Reg::Phys(next_arg_reg),
                });
                next_arg_reg += 1;
            } else {
                // Single v2.0 RF-relative ldm/ldb/ldbs directly from incoming slot!
                entry_insts.push(MInst::LoadFrame {
                    dst,
                    slot: SlotRef::Incoming(incoming_off),
                    offset: 0,
                    kind: LoadKind::from_ir_type(p.ty),
                    volatile: false,
                });
                incoming_off += 2;
            }
        }
        mfunc.incoming_fixed_stack_bytes = incoming_off;
        mfunc.blocks[0].insts.extend(entry_insts);
    }

    let mut next_jt = 0usize;
    let mut extra_blocks: Vec<MBlock> = Vec::new();
    let mut next_bb_id = func.blocks.len();

    // Lower each basic block
    for bb in &func.blocks {
        let bidx = bb.id.0 as usize;

        // Check if terminator CondBr can fuse with an immediately-producing ICmp, Drw, or Rect
        let mut fused_val: Option<ValueId> = None;
        let mut fused_term: Option<MTerm> = None;

        if let Terminator::CondBr {
            cond,
            then_bb,
            else_bb,
        } = bb.term
        {
            if use_counts.get(&cond).copied().unwrap_or(0) == 1 {
                if let Some((prod_idx, prod)) =
                    bb.insts.iter().enumerate().find(|(_, i)| i.dst == Some(cond))
                {
                    match &prod.kind {
                        InstKind::ICmp { pred, lhs, rhs } => {
                            fused_val = Some(cond);
                            if let Some(&imm) = const_vals.get(rhs) {
                                fused_term = Some(MTerm::CmpImmBr {
                                    pred: *pred,
                                    lhs: val_reg[lhs],
                                    imm,
                                    true_bb: then_bb.0 as usize,
                                    false_bb: else_bb.0 as usize,
                                });
                            } else if let Some(&imm) = const_vals.get(lhs) {
                                fused_term = Some(MTerm::CmpImmBr {
                                    pred: pred.swap(),
                                    lhs: val_reg[rhs],
                                    imm,
                                    true_bb: then_bb.0 as usize,
                                    false_bb: else_bb.0 as usize,
                                });
                            } else {
                                fused_term = Some(MTerm::CmpBr {
                                    pred: *pred,
                                    lhs: val_reg[lhs],
                                    rhs: val_reg[rhs],
                                    true_bb: then_bb.0 as usize,
                                    false_bb: else_bb.0 as usize,
                                });
                            }
                        }
                        InstKind::Intrinsic {
                            kind: C16Intrinsic::Drw,
                            args,
                            ..
                        } if args.len() == 3
                            && bb.insts[prod_idx + 1..]
                                .iter()
                                .all(|i| !i.has_side_effects() && !i.writes_memory()) =>
                        {
                            fused_val = Some(cond);
                            fused_term = Some(MTerm::DrwBr {
                                x: val_reg[&args[0]],
                                y: val_reg[&args[1]],
                                ptr: val_reg[&args[2]],
                                hit_bb: then_bb.0 as usize,
                                miss_bb: else_bb.0 as usize,
                            });
                        }
                        InstKind::Intrinsic {
                            kind: C16Intrinsic::Rect,
                            args,
                            ..
                        } if args.len() == 3
                            && bb.insts[prod_idx + 1..]
                                .iter()
                                .all(|i| !i.has_side_effects() && !i.writes_memory()) =>
                        {
                            fused_val = Some(cond);
                            fused_term = Some(MTerm::RectBr {
                                x: val_reg[&args[0]],
                                y: val_reg[&args[1]],
                                color: val_reg[&args[2]],
                                hit_bb: then_bb.0 as usize,
                                miss_bb: else_bb.0 as usize,
                            });
                        }
                        _ => {}
                    }
                }
            }
        }

        let mut out = std::mem::take(&mut mfunc.blocks[bidx].insts);

        for inst in &bb.insts {
            if fused_val.is_some() && inst.dst == fused_val {
                continue;
            }
            lower_inst(
                inst,
                func,
                &val_reg,
                &const_vals,
                &global_syms,
                &use_counts,
                &addr_ctx,
                &mut mfunc,
                &mut out,
            );
        }

        // Parallel-copy Phi lowering right before terminator!
        for succ in bb.term.successors() {
            let succ_bb = func.block(succ);
            if succ_bb.phis.is_empty() {
                continue;
            }
            let mut copies: Vec<(Reg, Reg)> = Vec::new();
            for phi in &succ_bb.phis {
                if let Some(&(_, src_v)) = phi.incoming.iter().find(|&&(p, _)| p == bb.id) {
                    let dst_r = val_reg[&phi.dst];
                    let src_r = val_reg[&src_v];
                    if dst_r != src_r {
                        copies.push((dst_r, src_r));
                    }
                }
            }
            emit_parallel_copies(&copies, &mut mfunc, &mut out);
        }

        // Lower terminator
        let term = if let Some(ft) = fused_term {
            ft
        } else {
            match &bb.term {
                Terminator::Br(t) => MTerm::Br(t.0 as usize),
                Terminator::CondBr {
                    cond,
                    then_bb,
                    else_bb,
                } => MTerm::CmpImmBr {
                    pred: ICmpPred::Ne,
                    lhs: val_reg[cond],
                    imm: 0,
                    true_bb: then_bb.0 as usize,
                    false_bb: else_bb.0 as usize,
                },
                Terminator::Ret(opt_v) => {
                    if let Some(v) = opt_v {
                        out.push(MInst::Mov {
                            dst: Reg::Phys(0),
                            src: val_reg[v],
                        });
                        MTerm::Ret { has_val: true }
                    } else {
                        MTerm::Ret { has_val: false }
                    }
                }
                Terminator::Unreachable => MTerm::Unreachable,
                Terminator::Switch {
                    val,
                    default_bb,
                    cases,
                } => lower_switch(
                    val_reg[val],
                    default_bb.0 as usize,
                    cases,
                    label_prefix,
                    &mut next_jt,
                    &mut next_bb_id,
                    &mut mfunc,
                    &mut extra_blocks,
                ),
            }
        };

        mfunc.blocks[bidx].insts = out;
        mfunc.blocks[bidx].term = term;
    }

    for eb in extra_blocks {
        mfunc.loop_depths.push(0);
        mfunc.blocks.push(eb);
    }

    // Eliminate dead pure definitions (e.g. Const / GlobalAddr / folded address adds)
    eliminate_dead_pure_defs(&mut mfunc);

    mfunc
}

fn eliminate_dead_pure_defs(mfunc: &mut MFunc) {
    loop {
        let mut used: HashSet<Reg> = HashSet::new();
        let mut buf = Vec::new();
        for bb in &mfunc.blocks {
            for inst in &bb.insts {
                buf.clear();
                inst.uses(&mut buf);
                // Destructive 2-op ALU/shift self-uses (`dst = dst op imm/reg`) must not
                // keep an otherwise dead SSA virtual register alive.
                let self_def = match inst {
                    MInst::AluImm { dst, .. }
                    | MInst::ShiftImm { dst, .. }
                    | MInst::ShiftReg { dst, .. } => Some(*dst),
                    _ => None,
                };
                for &r in &buf {
                    if self_def != Some(r) {
                        used.insert(r);
                    }
                }
            }
            buf.clear();
            bb.term.uses(&mut buf);
            for &r in &buf {
                used.insert(r);
            }
        }
        let mut removed = false;
        for bb in &mut mfunc.blocks {
            let before = bb.insts.len();
            bb.insts.retain(|inst| match inst {
                MInst::Ldi { dst, .. }
                | MInst::LdiSym { dst, .. }
                | MInst::FrameAddr { dst, .. }
                | MInst::Mov { dst, .. }
                | MInst::Not { dst, .. }
                | MInst::Neg { dst, .. }
                | MInst::ShiftImm { dst, .. }
                | MInst::ShiftReg { dst, .. } => matches!(dst, Reg::Phys(_)) || used.contains(dst),
                MInst::Alu3 {
                    op: AluOp::Add | AluOp::Sub | AluOp::And | AluOp::Or | AluOp::Xor | AluOp::Mul,
                    dst,
                    ..
                }
                | MInst::AluImm {
                    op: AluOp::Add | AluOp::Sub | AluOp::And | AluOp::Or | AluOp::Xor | AluOp::Mul,
                    dst,
                    ..
                } => matches!(dst, Reg::Phys(_)) || used.contains(dst),
                _ => true,
            });
            if bb.insts.len() != before {
                removed = true;
            }
        }
        if !removed {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_inst(
    inst: &IrInst,
    func: &IrFunc,
    val_reg: &HashMap<ValueId, Reg>,
    const_vals: &HashMap<ValueId, u16>,
    global_syms: &HashMap<ValueId, String>,
    use_counts: &HashMap<ValueId, usize>,
    addr_ctx: &AddrContext<'_>,
    mfunc: &mut MFunc,
    out: &mut Vec<MInst>,
) {
    let dst = inst.dst.map(|d| val_reg[&d]);

    match &inst.kind {
        InstKind::Const(c) => {
            if let Some(d) = dst {
                out.push(MInst::Ldi { dst: d, imm: *c });
            }
        }
        InstKind::Undef => {
            if let Some(d) = dst {
                out.push(MInst::Ldi { dst: d, imm: 0 });
            }
        }
        InstKind::GlobalAddr(sym) => {
            if let Some(d) = dst {
                out.push(MInst::LdiSym {
                    dst: d,
                    sym: sym.clone(),
                });
            }
        }
        InstKind::StackAddr(aid) => {
            if let Some(d) = dst {
                out.push(MInst::FrameAddr {
                    dst: d,
                    slot: SlotRef::Local(*aid),
                });
            }
        }
        InstKind::VaStart => {
            if let Some(d) = dst {
                out.push(MInst::FrameAddr {
                    dst: d,
                    slot: SlotRef::VaStart,
                });
            }
        }
        InstKind::Load { ptr, ty, volatile } => {
            let Some(d) = dst else {
                return;
            };
            let kind = LoadKind::from_ir_type(*ty);
            match addr_ctx.resolve(*ptr) {
                AddrTarget::Abs(addr) => out.push(MInst::LoadAbs {
                    dst: d,
                    addr,
                    kind,
                    volatile: *volatile,
                }),
                AddrTarget::Sym(sym) => out.push(MInst::LoadSym {
                    dst: d,
                    sym,
                    kind,
                    volatile: *volatile,
                }),
                AddrTarget::Frame(slot, offset) => out.push(MInst::LoadFrame {
                    dst: d,
                    slot,
                    offset,
                    kind,
                    volatile: *volatile,
                }),
                AddrTarget::RegOff(base, offset) => out.push(MInst::LoadReg {
                    dst: d,
                    base,
                    offset,
                    kind,
                    volatile: *volatile,
                }),
            }
        }
        InstKind::Store {
            ptr,
            val,
            ty,
            volatile,
        } => {
            let vr = val_reg[val];
            let is_byte = ty.is_8bit();
            match addr_ctx.resolve(*ptr) {
                AddrTarget::Abs(addr) => out.push(MInst::StoreAbs {
                    val: vr,
                    addr,
                    is_byte,
                    volatile: *volatile,
                }),
                AddrTarget::Sym(sym) => out.push(MInst::StoreSym {
                    val: vr,
                    sym,
                    is_byte,
                    volatile: *volatile,
                }),
                AddrTarget::Frame(slot, offset) => out.push(MInst::StoreFrame {
                    val: vr,
                    slot,
                    offset,
                    is_byte,
                    volatile: *volatile,
                }),
                AddrTarget::RegOff(base, offset) => out.push(MInst::StoreReg {
                    val: vr,
                    base,
                    offset,
                    is_byte,
                    volatile: *volatile,
                }),
            }
        }
        InstKind::UnaryOp { op, val } => {
            let Some(d) = dst else { return };
            let sr = val_reg[val];
            match op {
                IrUnaryOp::Not => out.push(MInst::Not { dst: d, src: sr }),
                IrUnaryOp::Neg => out.push(MInst::Neg { dst: d, src: sr }),
            }
        }
        InstKind::BinOp { op, lhs, rhs } => {
            let Some(d) = dst else { return };
            let lr = val_reg[lhs];
            let rr = val_reg[rhs];

            // Shifts (2-operand destructive -> MOV + Shift)
            if matches!(op, IrBinOp::Shl | IrBinOp::LShr | IrBinOp::AShr) {
                let sop = match op {
                    IrBinOp::Shl => ShiftOp::Shl,
                    IrBinOp::LShr => ShiftOp::Shr,
                    IrBinOp::AShr => ShiftOp::Sar,
                    _ => unreachable!(),
                };
                out.push(MInst::Mov { dst: d, src: lr });
                if let Some(&c) = const_vals.get(rhs) {
                    if c < 16 {
                        out.push(MInst::ShiftImm {
                            op: sop,
                            dst: d,
                            count: c as u8,
                        });
                    } else {
                        out.push(MInst::ShiftReg {
                            op: sop,
                            dst: d,
                            count: rr,
                        });
                    }
                } else {
                    out.push(MInst::ShiftReg {
                        op: sop,
                        dst: d,
                        count: rr,
                    });
                }
                return;
            }

            let aop = match op {
                IrBinOp::Add => AluOp::Add,
                IrBinOp::Sub => AluOp::Sub,
                IrBinOp::Mul => AluOp::Mul,
                IrBinOp::SDiv => AluOp::Div,
                IrBinOp::SRem => AluOp::Rem,
                IrBinOp::UDiv => AluOp::DivU,
                IrBinOp::URem => AluOp::RemU,
                IrBinOp::And => AluOp::And,
                IrBinOp::Or => AluOp::Or,
                IrBinOp::Xor => AluOp::Xor,
                _ => unreachable!(),
            };

            // Fold immediate operand when constant (MOV + 2-op AluImm; IRC coalesces MOV if lhs dies!)
            if let Some(&imm) = const_vals.get(rhs) {
                out.push(MInst::Mov { dst: d, src: lr });
                out.push(MInst::AluImm {
                    op: aop,
                    dst: d,
                    imm,
                });
            } else if op.is_commutative() && const_vals.contains_key(lhs) {
                let imm = const_vals[lhs];
                out.push(MInst::Mov { dst: d, src: rr });
                out.push(MInst::AluImm {
                    op: aop,
                    dst: d,
                    imm,
                });
            } else {
                out.push(MInst::Alu3 {
                    op: aop,
                    dst: d,
                    lhs: lr,
                    rhs: rr,
                });
            }
        }
        InstKind::ICmp { pred, lhs, rhs } => {
            let Some(d) = dst else { return };
            if let Some(&imm) = const_vals.get(rhs) {
                out.push(MInst::CmpImmSet {
                    pred: *pred,
                    dst: d,
                    lhs: val_reg[lhs],
                    imm,
                });
            } else if let Some(&imm) = const_vals.get(lhs) {
                out.push(MInst::CmpImmSet {
                    pred: pred.swap(),
                    dst: d,
                    lhs: val_reg[rhs],
                    imm,
                });
            } else {
                out.push(MInst::CmpSet {
                    pred: *pred,
                    dst: d,
                    lhs: val_reg[lhs],
                    rhs: val_reg[rhs],
                });
            }
        }
        InstKind::ZExt { val } | InstKind::Trunc { val } => {
            let Some(d) = dst else { return };
            out.push(MInst::Mov {
                dst: d,
                src: val_reg[val],
            });
            out.push(MInst::AluImm {
                op: AluOp::And,
                dst: d,
                imm: 0x00FF,
            });
        }
        InstKind::SExt { val } => {
            let Some(d) = dst else { return };
            out.push(MInst::Mov {
                dst: d,
                src: val_reg[val],
            });
            out.push(MInst::ShiftImm {
                op: ShiftOp::Shl,
                dst: d,
                count: 8,
            });
            out.push(MInst::ShiftImm {
                op: ShiftOp::Sar,
                dst: d,
                count: 8,
            });
        }
        InstKind::BoolNorm { val } => {
            let Some(d) = dst else { return };
            let src = if func.val_ty(*val).is_8bit() {
                let m = mfunc.new_vreg();
                out.push(MInst::Mov {
                    dst: m,
                    src: val_reg[val],
                });
                out.push(MInst::AluImm {
                    op: AluOp::And,
                    dst: m,
                    imm: 0x00FF,
                });
                m
            } else {
                val_reg[val]
            };
            out.push(MInst::CmpImmSet {
                pred: ICmpPred::Ne,
                dst: d,
                lhs: src,
                imm: 0,
            });
        }
        InstKind::MemCpy { dst: dp, src: sp, size } => {
            emit_inline_or_call_memcpy(val_reg[dp], val_reg[sp], *size, mfunc, out);
        }
        InstKind::MemSet { dst: dp, val, size } => {
            emit_inline_or_call_memset(val_reg[dp], *val, *size, mfunc, out);
        }
        InstKind::Call {
            callee,
            args,
            fixed_count,
            variadic: _,
            sret,
        } => {
            let mut reg_moves: Vec<(u8, Reg)> = Vec::new();
            let mut next_reg: u8 = 0;
            let mut out_off: u16 = 0;

            if let Some((sp, _)) = sret {
                reg_moves.push((0, val_reg[sp]));
                next_reg = 1;
            }

            // Split fixed vs variadic args:
            // Fixed scalar args (up to 4, or 3 with sret) -> R0..R3.
            // Overflow fixed scalar args, ByVal structs, and ALL variadic args -> static outgoing RF slots!
            for (idx, arg) in args.iter().enumerate() {
                let is_fixed = idx < *fixed_count;
                match arg {
                    CallArg::Scalar(v) => {
                        let vr = val_reg[v];
                        if is_fixed && next_reg < 4 {
                            reg_moves.push((next_reg, vr));
                            next_reg += 1;
                        } else {
                            out.push(MInst::StoreFrame {
                                val: vr,
                                slot: SlotRef::Outgoing(out_off),
                                offset: 0,
                                is_byte: false,
                                volatile: false,
                            });
                            out_off += 2;
                        }
                    }
                    CallArg::ByVal { ptr, size } => {
                        let slot_addr = mfunc.new_vreg();
                        out.push(MInst::FrameAddr {
                            dst: slot_addr,
                            slot: SlotRef::Outgoing(out_off),
                        });
                        emit_inline_or_call_memcpy(slot_addr, val_reg[ptr], *size, mfunc, out);
                        out_off += align_up(*size, 2);
                    }
                }
            }

            mfunc.max_outgoing_bytes = mfunc.max_outgoing_bytes.max(out_off);

            let mtarget = match callee {
                CallTarget::Direct(s) => MCallTarget::Direct(s.clone()),
                CallTarget::Indirect(v) => MCallTarget::Indirect(val_reg[v]),
            };

            for (r, src) in reg_moves {
                out.push(MInst::Mov {
                    dst: Reg::Phys(r),
                    src,
                });
            }

            let has_ret = dst.is_some() || sret.is_some();
            out.push(MInst::Call {
                target: mtarget,
                arg_regs: next_reg,
                has_ret,
            });

            if let Some(d) = dst {
                out.push(MInst::Mov {
                    dst: d,
                    src: Reg::Phys(0),
                });
            }
        }
        InstKind::Intrinsic { kind, args, imms } => match kind {
            C16Intrinsic::Nop => out.push(MInst::Nop),
            C16Intrinsic::Cls => out.push(MInst::Cls),
            C16Intrinsic::Vblnk => out.push(MInst::Vblnk),
            C16Intrinsic::Bgc => {
                if let Some(&c) = imms.first() {
                    out.push(MInst::Bgc((c & 0x0f) as u8));
                } else if let Some(a0) = args.first() {
                    if let Some(&c) = const_vals.get(a0) {
                        out.push(MInst::Bgc((c & 0x0f) as u8));
                    } else {
                        out.push(MInst::BgcReg(val_reg[a0]));
                    }
                }
            }
            C16Intrinsic::Spr => {
                if let Some(&wh) = imms.first() {
                    out.push(MInst::Spr(wh));
                } else if args.len() == 2 {
                    if let (Some(&w), Some(&h)) = (const_vals.get(&args[0]), const_vals.get(&args[1])) {
                        out.push(MInst::Spr(((h & 0xff) << 8) | (w & 0xff)));
                    } else {
                        out.push(MInst::SprReg {
                            w: val_reg[&args[0]],
                            h: val_reg[&args[1]],
                        });
                    }
                }
            }
            C16Intrinsic::Flip => {
                if imms.len() >= 2 {
                    out.push(MInst::Flip((imms[0] & 1) as u8, (imms[1] & 1) as u8));
                } else if args.len() == 2 {
                    let hc = const_vals.get(&args[0]).copied();
                    let vc = const_vals.get(&args[1]).copied();
                    match (hc, vc) {
                        (Some(h), Some(v)) => {
                            out.push(MInst::Flip(u8::from(h != 0), u8::from(v != 0)));
                        }
                        (Some(0), None) => {
                            out.push(MInst::FlipReg(val_reg[&args[1]]));
                        }
                        (None, Some(0)) => {
                            let tmp = mfunc.new_vreg();
                            out.push(MInst::Mov {
                                dst: tmp,
                                src: val_reg[&args[0]],
                            });
                            out.push(MInst::ShiftImm {
                                op: ShiftOp::Shl,
                                dst: tmp,
                                count: 1,
                            });
                            out.push(MInst::FlipReg(tmp));
                        }
                        _ => {
                            let tmp = mfunc.new_vreg();
                            out.push(MInst::Mov {
                                dst: tmp,
                                src: val_reg[&args[0]],
                            });
                            out.push(MInst::ShiftImm {
                                op: ShiftOp::Shl,
                                dst: tmp,
                                count: 1,
                            });
                            out.push(MInst::Alu3 {
                                op: AluOp::Or,
                                dst: tmp,
                                lhs: tmp,
                                rhs: val_reg[&args[1]],
                            });
                            out.push(MInst::FlipReg(tmp));
                        }
                    }
                }
            }
            C16Intrinsic::Rnd => {
                if let Some(d) = dst {
                    if let Some(&max) = imms.first() {
                        out.push(MInst::Rnd { dst: d, max });
                    } else if let Some(a0) = args.first() {
                        if let Some(&max) = const_vals.get(a0) {
                            out.push(MInst::Rnd { dst: d, max });
                        } else {
                            out.push(MInst::RndReg {
                                dst: d,
                                max: val_reg[a0],
                            });
                        }
                    }
                }
            }
            C16Intrinsic::Drw => {
                if args.len() == 3 {
                    let ret_used = inst
                        .dst
                        .map(|id| use_counts.get(&id).copied().unwrap_or(0) > 0)
                        .unwrap_or(false);
                    if ret_used {
                        if let Some(d) = dst {
                            out.push(MInst::DrwSet {
                                dst: d,
                                x: val_reg[&args[0]],
                                y: val_reg[&args[1]],
                                ptr: val_reg[&args[2]],
                            });
                        }
                    } else {
                        out.push(MInst::Drw {
                            x: val_reg[&args[0]],
                            y: val_reg[&args[1]],
                            ptr: val_reg[&args[2]],
                        });
                    }
                }
            }
            C16Intrinsic::Rect => {
                if args.len() == 3 {
                    let ret_used = inst
                        .dst
                        .map(|id| use_counts.get(&id).copied().unwrap_or(0) > 0)
                        .unwrap_or(false);
                    if ret_used {
                        if let Some(d) = dst {
                            out.push(MInst::RectSet {
                                dst: d,
                                x: val_reg[&args[0]],
                                y: val_reg[&args[1]],
                                color: val_reg[&args[2]],
                            });
                        }
                    } else {
                        out.push(MInst::Rect {
                            x: val_reg[&args[0]],
                            y: val_reg[&args[1]],
                            color: val_reg[&args[2]],
                        });
                    }
                }
            }
            C16Intrinsic::Pal => {
                if let Some(a0) = args.first() {
                    if let Some(sym) = global_syms.get(a0) {
                        out.push(MInst::PalSym(sym.clone()));
                    } else {
                        out.push(MInst::Pal(val_reg[a0]));
                    }
                }
            }
            C16Intrinsic::Snd0 => out.push(MInst::Snd0),
            C16Intrinsic::Snd0c => out.push(MInst::Snd0c),
            C16Intrinsic::Snd1 => out.push(MInst::Snd1(imms[0])),
            C16Intrinsic::Snd2 => out.push(MInst::Snd2(imms[0])),
            C16Intrinsic::Snd3 => out.push(MInst::Snd3(imms[0])),
            C16Intrinsic::Snp => {
                if let Some(a0) = args.first() {
                    if let Some(&ms) = imms.first() {
                        out.push(MInst::Snp {
                            freq: val_reg[a0],
                            ms,
                        });
                    } else if let Some(a1) = args.get(1) {
                        if let Some(&ms) = const_vals.get(a1) {
                            out.push(MInst::Snp {
                                freq: val_reg[a0],
                                ms,
                            });
                        } else {
                            out.push(MInst::SnpReg {
                                freq: val_reg[a0],
                                ms: val_reg[a1],
                            });
                        }
                    }
                }
            }
            C16Intrinsic::Sng => {
                if imms.len() >= 2 {
                    out.push(MInst::Sng {
                        ad: imms[0] as u8,
                        vtsr: imms[1],
                    });
                } else if args.len() == 2 {
                    if let (Some(&ad), Some(&vtsr)) =
                        (const_vals.get(&args[0]), const_vals.get(&args[1]))
                    {
                        out.push(MInst::Sng {
                            ad: (ad & 0xff) as u8,
                            vtsr,
                        });
                    } else {
                        out.push(MInst::SngReg {
                            ad: val_reg[&args[0]],
                            vtsr: val_reg[&args[1]],
                        });
                    }
                }
            }
            C16Intrinsic::Snc => {
                if let Some(&ch) = imms.first() {
                    out.push(MInst::Snc((ch & 3) as u8));
                } else if let Some(a0) = args.first() {
                    if let Some(&ch) = const_vals.get(a0) {
                        out.push(MInst::Snc((ch & 3) as u8));
                    } else {
                        out.push(MInst::SncReg(val_reg[a0]));
                    }
                }
            }
            C16Intrinsic::StackPtr => {
                if let Some(d) = dst {
                    out.push(MInst::Mov {
                        dst: d,
                        src: Reg::Phys(REG_RF),
                    });
                }
            }
        },
        InstKind::InlineAsm(s) => out.push(MInst::InlineAsm(s.clone())),
    }
}

fn emit_inline_or_call_memcpy(
    dst_ptr: Reg,
    src_ptr: Reg,
    size: u16,
    mfunc: &mut MFunc,
    out: &mut Vec<MInst>,
) {
    if size == 0 {
        return;
    }
    if size <= 8 {
        let mut off: u16 = 0;
        while off + 2 <= size {
            let w = mfunc.new_vreg();
            out.push(MInst::LoadReg {
                dst: w,
                base: src_ptr,
                offset: off,
                kind: LoadKind::Word,
                volatile: false,
            });
            out.push(MInst::StoreReg {
                val: w,
                base: dst_ptr,
                offset: off,
                is_byte: false,
                volatile: false,
            });
            off += 2;
        }
        if off < size {
            let sb = mfunc.new_vreg();
            out.push(MInst::LoadReg {
                dst: sb,
                base: src_ptr,
                offset: off,
                kind: LoadKind::ByteU,
                volatile: false,
            });
            out.push(MInst::StoreReg {
                val: sb,
                base: dst_ptr,
                offset: off,
                is_byte: true,
                volatile: false,
            });
        }
        return;
    }

    // Call `_memcpy(dst, src, size)`
    let sz_reg = mfunc.new_vreg();
    out.push(MInst::Ldi { dst: sz_reg, imm: size });
    out.push(MInst::Mov { dst: Reg::Phys(0), src: dst_ptr });
    out.push(MInst::Mov { dst: Reg::Phys(1), src: src_ptr });
    out.push(MInst::Mov { dst: Reg::Phys(2), src: sz_reg });
    out.push(MInst::Call {
        target: MCallTarget::Direct("_memcpy".to_string()),
        arg_regs: 3,
        has_ret: false,
    });
}

fn emit_inline_or_call_memset(
    dst_ptr: Reg,
    val: u8,
    size: u16,
    mfunc: &mut MFunc,
    out: &mut Vec<MInst>,
) {
    if size == 0 {
        return;
    }
    if size <= 8 {
        let word = ((val as u16) << 8) | (val as u16);
        let wreg = mfunc.new_vreg();
        out.push(MInst::Ldi { dst: wreg, imm: word });
        let mut off: u16 = 0;
        while off + 2 <= size {
            out.push(MInst::StoreReg {
                val: wreg,
                base: dst_ptr,
                offset: off,
                is_byte: false,
                volatile: false,
            });
            off += 2;
        }
        if off < size {
            out.push(MInst::StoreReg {
                val: wreg,
                base: dst_ptr,
                offset: off,
                is_byte: true,
                volatile: false,
            });
        }
        return;
    }

    let vreg = mfunc.new_vreg();
    let sz_reg = mfunc.new_vreg();
    out.push(MInst::Ldi { dst: vreg, imm: val as u16 });
    out.push(MInst::Ldi { dst: sz_reg, imm: size });
    out.push(MInst::Mov { dst: Reg::Phys(0), src: dst_ptr });
    out.push(MInst::Mov { dst: Reg::Phys(1), src: vreg });
    out.push(MInst::Mov { dst: Reg::Phys(2), src: sz_reg });
    out.push(MInst::Call {
        target: MCallTarget::Direct("_memset".to_string()),
        arg_regs: 3,
        has_ret: false,
    });
}

/// Sequentializes a set of parallel copies `(dst, src)` into `Mov` instructions,
/// breaking cycles like `(a, b), (b, a)` with a fresh scratch VReg.
pub fn emit_parallel_copies(copies: &[(Reg, Reg)], mfunc: &mut MFunc, out: &mut Vec<MInst>) {
    let mut pending: Vec<(Reg, Reg)> = copies
        .iter()
        .copied()
        .filter(|(d, s)| d != s)
        .collect();

    while !pending.is_empty() {
        let srcs: HashSet<Reg> = pending.iter().map(|&(_, s)| s).collect();
        if let Some(idx) = pending.iter().position(|&(d, _)| !srcs.contains(&d)) {
            let (d, s) = pending.remove(idx);
            out.push(MInst::Mov { dst: d, src: s });
        } else {
            // Break cycle: save `src` of pending[0] into a fresh scratch VReg
            let (_, cycle_src) = pending[0];
            let tmp = mfunc.new_vreg();
            out.push(MInst::Mov {
                dst: tmp,
                src: cycle_src,
            });
            for (_, s) in &mut pending {
                if *s == cycle_src {
                    *s = tmp;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_switch(
    val: Reg,
    default_bb: usize,
    cases: &[(u16, BlockId)],
    label_prefix: &str,
    next_jt: &mut usize,
    next_bb_id: &mut usize,
    mfunc: &mut MFunc,
    extra_blocks: &mut Vec<MBlock>,
) -> MTerm {
    if cases.is_empty() {
        return MTerm::Br(default_bb);
    }

    // Check if dense enough for a jump table
    let min_v = cases.iter().map(|&(k, _)| k).min().unwrap();
    let max_v = cases.iter().map(|&(k, _)| k).max().unwrap();
    let span = (max_v as u32) - (min_v as u32) + 1;

    if cases.len() >= 4 && span <= 64 && span <= (cases.len() as u32) * 2 {
        let mut table_targets = vec![default_bb; span as usize];
        for &(k, b) in cases {
            table_targets[(k - min_v) as usize] = b.0 as usize;
        }
        let table_label = format!("{}_jt{}", label_prefix, *next_jt);
        *next_jt += 1;
        let target_labels = table_targets
            .iter()
            .map(|&b| format!("{}_b{}", label_prefix, b))
            .collect();
        mfunc.jump_tables.push(MJumpTable {
            label: table_label.clone(),
            target_labels,
        });
        let tmp1 = mfunc.new_vreg();
        let tmp2 = mfunc.new_vreg();
        return MTerm::JumpTableBr {
            val,
            min_val: min_v,
            table_label,
            default_bb,
            targets: table_targets,
            tmp1,
            tmp2,
        };
    }

    // Sparse switch: chain of CmpImmBr(Eq) blocks
    if cases.len() == 1 {
        return MTerm::CmpImmBr {
            pred: ICmpPred::Eq,
            lhs: val,
            imm: cases[0].0,
            true_bb: cases[0].1 .0 as usize,
            false_bb: default_bb,
        };
    }

    let first_next = *next_bb_id;
    for (i, &(k, target)) in cases.iter().enumerate().skip(1) {
        let cur_id = *next_bb_id;
        *next_bb_id += 1;
        let is_last = i + 1 == cases.len();
        let false_bb = if is_last { default_bb } else { *next_bb_id };
        extra_blocks.push(MBlock {
            id: cur_id,
            label: format!("{}_sw{}", label_prefix, cur_id),
            insts: Vec::new(),
            term: MTerm::CmpImmBr {
                pred: ICmpPred::Eq,
                lhs: val,
                imm: k,
                true_bb: target.0 as usize,
                false_bb,
            },
        });
    }

    MTerm::CmpImmBr {
        pred: ICmpPred::Eq,
        lhs: val,
        imm: cases[0].0,
        true_bb: cases[0].1 .0 as usize,
        false_bb: first_next,
    }
}
