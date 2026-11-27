use std::collections::HashMap;

use crate::backend::mir::*;

const FLAG_C: u8 = 1 << 0;
const FLAG_Z: u8 = 1 << 1;
const FLAG_O: u8 = 1 << 2;
const FLAG_N: u8 = 1 << 3;
const FLAGS_ZN: u8 = FLAG_Z | FLAG_N;
const FLAGS_CO: u8 = FLAG_C | FLAG_O;
const FLAGS_ALL: u8 = FLAG_C | FLAG_Z | FLAG_O | FLAG_N;

fn cond_flags_read(cond: CondCode) -> u8 {
    match cond {
        CondCode::Z | CondCode::Nz => FLAG_Z,
        CondCode::C | CondCode::Nc | CondCode::Ae | CondCode::B => FLAG_C,
        CondCode::A | CondCode::Be => FLAG_C | FLAG_Z,
        CondCode::G | CondCode::Le => FLAG_O | FLAG_N | FLAG_Z,
        CondCode::Ge | CondCode::L => FLAG_O | FLAG_N,
    }
}

/// Bitmask of architectural flags (`C, Z, O, N`) that `inst` may read.
fn inst_flags_read(inst: &MInst) -> u8 {
    match inst {
        MInst::JmpCond { cond, .. }
        | MInst::SetCond { cond, .. }
        | MInst::Cmov { cond, .. } => cond_flags_read(*cond),
        MInst::InlineAsm(_) => FLAGS_ALL,
        _ => 0,
    }
}

/// Bitmask of architectural flags (`C, Z, O, N`) unconditionally overwritten by `inst`
/// (matches Chip16 v2.0 ISA spec `Instructions.md`).
fn inst_flags_written(inst: &MInst) -> u8 {
    match inst {
        MInst::Cmp { .. }
        | MInst::CmpImm { .. }
        | MInst::SubRf(_)
        | MInst::AddRf(_)
        | MInst::Call { .. }
        | MInst::Ret => FLAGS_ALL,
        MInst::AluImm { op, .. } | MInst::Alu3 { op, .. } => match op {
            AluOp::Add | AluOp::Sub => FLAGS_ALL,
            AluOp::Mul | AluOp::Div | AluOp::DivU => FLAG_C | FLAG_Z | FLAG_N,
            AluOp::And | AluOp::Or | AluOp::Xor | AluOp::Rem | AluOp::RemU => FLAGS_ZN,
        },
        MInst::ShiftImm { .. }
        | MInst::ShiftReg { .. }
        | MInst::Not { .. }
        | MInst::Neg { .. } => FLAGS_ZN,
        MInst::Drw { .. } | MInst::Rect { .. } => FLAG_C,
        _ => 0,
    }
}

/// Returns true iff every flag bit in `needed` is definitely overwritten (or discarded
/// by call/ret/block exit when `has_inline_asm` is false) before any instruction can read it.
fn flags_dead_from(insts: &[MInst], start: usize, mut needed: u8, has_inline_asm: bool) -> bool {
    if needed == 0 {
        return true;
    }
    for inst in &insts[start..] {
        if (inst_flags_read(inst) & needed) != 0 {
            return false;
        }
        needed &= !inst_flags_written(inst);
        if needed == 0 {
            return true;
        }
        if matches!(inst, MInst::JmpLabel(_) | MInst::JmpReg(_)) {
            // In compiler-generated MIR, flags are never live across basic-block boundaries.
            // Be conservative if the function contains inline assembly.
            return !has_inline_asm;
        }
    }
    !has_inline_asm
}

/// Safe machine-level peephole optimizer running after frame finalization.
pub fn run_peephole(func: &mut MFunc) {
    let has_inline_asm = func
        .blocks
        .iter()
        .any(|b| b.insts.iter().any(|i| matches!(i, MInst::InlineAsm(_))));

    // 1. Per-block peepholes
    for bidx in 0..func.blocks.len() {
        let next_label = func.blocks.get(bidx + 1).map(|b| b.label.clone());
        let mut insts = std::mem::take(&mut func.blocks[bidx].insts);

        loop {
            let mut changed = false;
            let mut out = Vec::with_capacity(insts.len());
            let mut i = 0;

            while i < insts.len() {
                // 1. Remove trivial no-op instructions
                match &insts[i] {
                    MInst::Mov { dst, src } if dst == src => {
                        i += 1;
                        changed = true;
                        continue;
                    }
                    MInst::Cmov { dst, src, .. } if dst == src => {
                        i += 1;
                        changed = true;
                        continue;
                    }
                    MInst::AluImm {
                        op: AluOp::Add | AluOp::Sub | AluOp::Or | AluOp::Xor,
                        imm: 0,
                        ..
                    }
                    | MInst::ShiftImm { count: 0, .. } => {
                        let written = inst_flags_written(&insts[i]);
                        if flags_dead_from(&insts, i + 1, written, has_inline_asm) {
                            i += 1;
                            changed = true;
                            continue;
                        }
                    }
                    MInst::JmpLabel(lbl)
                        if i + 1 == insts.len() && next_label.as_deref() == Some(lbl.as_str()) =>
                    {
                        i += 1;
                        changed = true;
                        continue;
                    }
                    _ => {}
                }

                // 2. Triple-instruction peepholes
                if i + 2 < insts.len() {
                    // Redundant `andi rx, 0x00ff; mov ry, rx; andi ry, 0x00ff` -> drop second andi
                    // (`mov` preserves flags, and the first `andi` already set identical Z and N=0.)
                    if let (
                        MInst::AluImm {
                            op: AluOp::And,
                            dst: d1,
                            imm: 0x00FF,
                        },
                        MInst::Mov { dst: d2, src: s2 },
                        MInst::AluImm {
                            op: AluOp::And,
                            dst: d3,
                            imm: 0x00FF,
                        },
                    ) = (&insts[i], &insts[i + 1], &insts[i + 2])
                    {
                        if d1 == s2 && d2 == d3 {
                            out.push(insts[i].clone());
                            out.push(insts[i + 1].clone());
                            i += 3;
                            changed = true;
                            continue;
                        }
                    }

                    // Redundant sign-extension immediately after `ldbs rx, ...; shl rx, 8; sar rx, 8`
                    // Safe only when Z/N flags produced by `sar` are dead after `i + 3`.
                    let ldbs_dst = match &insts[i] {
                        MInst::LoadReg {
                            dst,
                            kind: LoadKind::ByteS,
                            ..
                        }
                        | MInst::LoadSym {
                            dst,
                            kind: LoadKind::ByteS,
                            ..
                        }
                        | MInst::LoadAbs {
                            dst,
                            kind: LoadKind::ByteS,
                            ..
                        } => Some(*dst),
                        _ => None,
                    };
                    if let (
                        Some(d1),
                        MInst::ShiftImm {
                            op: ShiftOp::Shl,
                            dst: d2,
                            count: 8,
                        },
                        MInst::ShiftImm {
                            op: ShiftOp::Sar,
                            dst: d3,
                            count: 8,
                        },
                    ) = (ldbs_dst, &insts[i + 1], &insts[i + 2])
                    {
                        if d1 == *d2
                            && d1 == *d3
                            && flags_dead_from(&insts, i + 3, FLAGS_ZN, has_inline_asm)
                        {
                            out.push(insts[i].clone());
                            i += 3;
                            changed = true;
                            continue;
                        }
                    }

                    // Redundant `alu/shift dst=rx; cmpi rx, 0; jz/jnz .L` or `setz/setnz ry` -> drop `cmpi rx, 0`
                    // Every Chip16 ALU/shift/not/neg op sets Z and N identically to `cmpi rx, 0`,
                    // but may leave C/O different, so C/O must be dead after `i + 2`.
                    let alu_sets_z_dst = match &insts[i] {
                        MInst::AluImm { dst, .. }
                        | MInst::Alu3 { dst, .. }
                        | MInst::ShiftImm { dst, .. }
                        | MInst::ShiftReg { dst, .. }
                        | MInst::Not { dst, .. }
                        | MInst::Neg { dst, .. } => Some(*dst),
                        _ => None,
                    };
                    let consumes_z_only = matches!(
                        &insts[i + 2],
                        MInst::JmpCond {
                            cond: CondCode::Z | CondCode::Nz,
                            ..
                        } | MInst::SetCond {
                            cond: CondCode::Z | CondCode::Nz,
                            ..
                        }
                    );
                    if let (Some(adst), MInst::CmpImm { lhs, imm: 0 }) = (alu_sets_z_dst, &insts[i + 1])
                    {
                        if consumes_z_only
                            && adst == *lhs
                            && flags_dead_from(&insts, i + 3, FLAGS_CO, has_inline_asm)
                        {
                            out.push(insts[i].clone());
                            out.push(insts[i + 2].clone());
                            i += 3;
                            changed = true;
                            continue;
                        }
                    }
                }

                // 3. Pairwise peepholes
                if i + 1 < insts.len() {
                    // Invert conditional branch onto fallthrough:
                    // `jcc .Lnext; jmp .Lother` (at block end where next_label == .Lnext) -> `j!cc .Lother`
                    if i + 2 == insts.len() {
                        if let (
                            MInst::JmpCond { cond, label: t_lbl },
                            MInst::JmpLabel(f_lbl),
                        ) = (&insts[i], &insts[i + 1])
                        {
                            if next_label.as_deref() == Some(t_lbl.as_str()) {
                                out.push(MInst::JmpCond {
                                    cond: cond.invert(),
                                    label: f_lbl.clone(),
                                });
                                i += 2;
                                changed = true;
                                continue;
                            }
                        }
                    }

                    // `cmp rx, ry; jz .L` -> `jme rx, ry, .L`
                    // `jme` writes no flags, so all flags from `cmp` must be dead after `i + 1`.
                    if let (
                        MInst::Cmp { lhs, rhs },
                        MInst::JmpCond {
                            cond: CondCode::Z,
                            label,
                        },
                    ) = (&insts[i], &insts[i + 1])
                    {
                        if flags_dead_from(&insts, i + 2, FLAGS_ALL, has_inline_asm) {
                            out.push(MInst::JmpEq {
                                lhs: *lhs,
                                rhs: *rhs,
                                label: label.clone(),
                            });
                            i += 2;
                            changed = true;
                            continue;
                        }
                    }

                    // Redundant zero-extension after `ldb`, `set<cc>`, or `andi rx, 0x00ff`
                    // Safe after `ldb`/`set<cc>` only when Z/N flags from `andi` are dead.
                    let zero_ext_byte_dst = match &insts[i] {
                        MInst::LoadReg {
                            dst,
                            kind: LoadKind::ByteU,
                            ..
                        }
                        | MInst::LoadSym {
                            dst,
                            kind: LoadKind::ByteU,
                            ..
                        }
                        | MInst::LoadAbs {
                            dst,
                            kind: LoadKind::ByteU,
                            ..
                        }
                        | MInst::SetCond { dst, .. } => Some(*dst),
                        MInst::AluImm {
                            op: AluOp::And,
                            dst,
                            imm: 0x00FF,
                        } => Some(*dst),
                        _ => None,
                    };
                    if let (
                        Some(d1),
                        MInst::AluImm {
                            op: AluOp::And,
                            dst: d2,
                            imm: 0x00FF,
                        },
                    ) = (zero_ext_byte_dst, &insts[i + 1])
                    {
                        let producer_already_set_zn = matches!(
                            &insts[i],
                            MInst::AluImm {
                                op: AluOp::And,
                                imm: 0x00FF,
                                ..
                            }
                        );
                        if d1 == *d2
                            && (producer_already_set_zn
                                || flags_dead_from(&insts, i + 2, FLAGS_ZN, has_inline_asm))
                        {
                            out.push(insts[i].clone());
                            i += 2;
                            changed = true;
                            continue;
                        }
                    }

                    // Redundant `mov rx, ry; mov ry, rx` -> `mov rx, ry`
                    if let (
                        MInst::Mov { dst: d1, src: s1 },
                        MInst::Mov { dst: d2, src: s2 },
                    ) = (&insts[i], &insts[i + 1])
                    {
                        if d1 == s2 && s1 == d2 {
                            out.push(insts[i].clone());
                            i += 2;
                            changed = true;
                            continue;
                        }
                    }

                    // Pure dead register overwrite: `ldi/ldisym rx, A; ldi/ldisym/mov rx, B` (where B != rx)
                    let first_is_pure_load = match &insts[i] {
                        MInst::Ldi { dst, .. } | MInst::LdiSym { dst, .. } => Some(*dst),
                        _ => None,
                    };
                    if let Some(d1) = first_is_pure_load {
                        let overwritten = match &insts[i + 1] {
                            MInst::Ldi { dst: d2, .. } | MInst::LdiSym { dst: d2, .. } => d1 == *d2,
                            MInst::Mov { dst: d2, src: s2 } => d1 == *d2 && *s2 != d1,
                            _ => false,
                        };
                        if overwritten {
                            i += 1;
                            changed = true;
                            continue;
                        }
                    }
                }

                out.push(insts[i].clone());
                i += 1;
            }

            insts = out;
            if !changed {
                break;
            }
        }

        func.blocks[bidx].insts = insts;
    }

    // 2. Thread jumps over empty fallthrough blocks & drop redundant fallthrough jumps (to fixed point)
    thread_empty_blocks(func);

    // 3. Cross-block if-conversion to Chip16 v2.0 `cmov<cc>` for tiny single-mov diamonds
    run_cmov_if_conversion(func);

    // 4. Re-thread any blocks emptied by cmov if-conversion
    thread_empty_blocks(func);
}

fn effective_block(blocks: &[MBlock], mut b: usize) -> usize {
    while b + 1 < blocks.len() && blocks[b].insts.is_empty() {
        b += 1;
    }
    b
}

fn thread_empty_blocks(func: &mut MFunc) {
    let n = func.blocks.len();
    if n < 2 {
        return;
    }

    loop {
        let mut changed = false;

        // 1. Redirect any jump/table entry targeting an empty block to its effective fallthrough
        let mut redirect: HashMap<String, String> = HashMap::new();
        for b in 0..n {
            let eff = effective_block(&func.blocks, b);
            if eff != b {
                redirect.insert(func.blocks[b].label.clone(), func.blocks[eff].label.clone());
            }
        }
        if !redirect.is_empty() {
            for bb in &mut func.blocks {
                for inst in &mut bb.insts {
                    match inst {
                        MInst::JmpCond { label, .. }
                        | MInst::JmpEq { label, .. }
                        | MInst::JmpLabel(label) => {
                            if let Some(new_lbl) = redirect.get(label) {
                                if *label != *new_lbl {
                                    *label = new_lbl.clone();
                                    changed = true;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            for jt in &mut func.jump_tables {
                for lbl in &mut jt.target_labels {
                    if let Some(new_lbl) = redirect.get(lbl) {
                        if *lbl != *new_lbl {
                            *lbl = new_lbl.clone();
                            changed = true;
                        }
                    }
                }
            }
        }

        // 2. Drop trailing `jmp L` when `L` is the effective fallthrough block
        for b in 0..n - 1 {
            let fallthrough = func.blocks[effective_block(&func.blocks, b + 1)].label.clone();
            if matches!(func.blocks[b].insts.last(), Some(MInst::JmpLabel(l)) if *l == fallthrough)
            {
                func.blocks[b].insts.pop();
                changed = true;
            }
        }

        if !changed {
            break;
        }
    }
}

fn count_label_refs(func: &MFunc) -> HashMap<String, usize> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for bb in &func.blocks {
        for inst in &bb.insts {
            match inst {
                MInst::JmpCond { label, .. }
                | MInst::JmpEq { label, .. }
                | MInst::JmpLabel(label) => {
                    *counts.entry(label.clone()).or_insert(0) += 1;
                }
                _ => {}
            }
        }
    }
    for jt in &func.jump_tables {
        for lbl in &jt.target_labels {
            *counts.entry(lbl.clone()).or_insert(0) += 1;
        }
    }
    counts
}

fn range_has_no_refs(blocks: &[MBlock], refs: &HashMap<String, usize>, lo: usize, hi_incl: usize) -> bool {
    for k in lo..=hi_incl {
        if refs.get(&blocks[k].label).copied().unwrap_or(0) != 0 {
            return false;
        }
    }
    true
}

fn run_cmov_if_conversion(func: &mut MFunc) {
    if func.blocks.len() < 3 {
        return;
    }
    let mut refs = count_label_refs(func);

    let mut b = 0;
    while b + 2 < func.blocks.len() {
        let Some(MInst::JmpCond { cond, label }) = func.blocks[b].insts.last().cloned() else {
            b += 1;
            continue;
        };

        let b1 = effective_block(&func.blocks, b + 1);
        if b1 + 1 >= func.blocks.len() {
            b += 1;
            continue;
        }
        // Every block from b+1 through b1 (including skipped empty blocks!) must have 0 incoming refs,
        // otherwise an external jump to a skipped empty block would fall through into cleared b1.
        if !range_has_no_refs(&func.blocks, &refs, b + 1, b1) {
            b += 1;
            continue;
        }

        let b2 = effective_block(&func.blocks, b1 + 1);

        // Pattern 1 (if-then):
        //   b : ...; j<cond> L_b2
        //   b1: mov dst, src      (unreferenced label, falls through to b2)
        //   b2: L_b2: ...
        // -> replace j<cond> + b1 with `cmov<!cond> dst, src`
        if label == func.blocks[b2].label && func.blocks[b1].insts.len() == 1 {
            if let MInst::Mov { dst, src } = func.blocks[b1].insts[0] {
                func.blocks[b].insts.pop();
                if let Some(c) = refs.get_mut(&label) {
                    *c = c.saturating_sub(1);
                }
                if dst != src {
                    func.blocks[b].insts.push(MInst::Cmov {
                        cond: cond.invert(),
                        dst,
                        src,
                    });
                }
                func.blocks[b1].insts.clear();
                b = b2;
                continue;
            }
        }

        // Pattern 2 (if-then-else diamond):
        //   b : ...; j<cond> L_b2
        //   b1: mov dst, s1; jmp L_b3   (unreferenced label)
        //   b2: mov dst, s2             (referenced ONLY by b's j<cond>, no refs to empty blocks in b1+1..b2)
        //   b3: L_b3: ...
        let intervening_b1_b2_clean = b1 + 1 == b2
            || range_has_no_refs(&func.blocks, &refs, b1 + 1, b2 - 1);
        if b2 + 1 < func.blocks.len()
            && label == func.blocks[b2].label
            && intervening_b1_b2_clean
            && refs.get(&func.blocks[b2].label).copied().unwrap_or(0) == 1
            && func.blocks[b1].insts.len() == 2
            && func.blocks[b2].insts.len() == 1
        {
            let b3 = effective_block(&func.blocks, b2 + 1);
            if let (
                MInst::Mov { dst: d1, src: s1 },
                MInst::JmpLabel(ref join_lbl),
                MInst::Mov { dst: d2, src: s2 },
            ) = (
                &func.blocks[b1].insts[0],
                &func.blocks[b1].insts[1],
                &func.blocks[b2].insts[0],
            ) {
                if d1 == d2 && *join_lbl == func.blocks[b3].label {
                    let (dst, s1, s2) = (*d1, *s1, *s2);
                    let join_lbl_owned = join_lbl.clone();
                    func.blocks[b].insts.pop();
                    if let Some(c) = refs.get_mut(&label) {
                        *c = c.saturating_sub(1);
                    }
                    if let Some(c) = refs.get_mut(&join_lbl_owned) {
                        *c = c.saturating_sub(1);
                    }
                    if dst == s2 {
                        if dst != s1 {
                            func.blocks[b].insts.push(MInst::Cmov {
                                cond: cond.invert(),
                                dst,
                                src: s1,
                            });
                        }
                    } else if dst == s1 {
                        if dst != s2 {
                            func.blocks[b].insts.push(MInst::Cmov {
                                cond,
                                dst,
                                src: s2,
                            });
                        }
                    } else {
                        func.blocks[b].insts.push(MInst::Mov { dst, src: s1 });
                        func.blocks[b].insts.push(MInst::Cmov {
                            cond,
                            dst,
                            src: s2,
                        });
                    }
                    func.blocks[b1].insts.clear();
                    func.blocks[b2].insts.clear();
                    b = b3;
                    continue;
                }
            }
        }

        b += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::sema::Linkage;

    fn mk_func(blocks: Vec<(&str, Vec<MInst>)>) -> MFunc {
        MFunc {
            name: "test_fn".to_string(),
            linkage: Linkage::External,
            blocks: blocks
                .into_iter()
                .enumerate()
                .map(|(id, (lbl, insts))| MBlock {
                    id,
                    label: lbl.to_string(),
                    insts,
                    term: MTerm::Unreachable,
                })
                .collect(),
            num_vregs: 0,
            unspillable: Vec::new(),
            allocas: Vec::new(),
            num_spills: 0,
            max_outgoing_bytes: 0,
            incoming_fixed_stack_bytes: 0,
            used_callee_saved: Vec::new(),
            jump_tables: Vec::new(),
            loop_depths: Vec::new(),
        }
    }

    #[test]
    fn keeps_zero_alu_and_shift_when_flags_are_live() {
        // `shl r0, 0; cmpi r0, 0; jnz .L1` -> pass 1 drops `cmpi`, pass 2 MUST keep `shl r0, 0`!
        let mut f = mk_func(vec![
            (
                ".Lb0",
                vec![
                    MInst::ShiftImm {
                        op: ShiftOp::Shl,
                        dst: Reg::Phys(0),
                        count: 0,
                    },
                    MInst::CmpImm {
                        lhs: Reg::Phys(0),
                        imm: 0,
                    },
                    MInst::JmpCond {
                        cond: CondCode::Nz,
                        label: ".Lb1".to_string(),
                    },
                ],
            ),
            (".Lb1", vec![MInst::Ret]),
        ]);
        run_peephole(&mut f);
        // Either `cmpi r0, 0; jnz` or `shl r0, 0; jnz` must remain (a flag producer before jnz!)
        let b0 = &f.blocks[0].insts;
        assert_eq!(b0.len(), 2, "must keep a Z-flag producer before jnz: {:?}", b0);
        assert!(matches!(b0[0], MInst::CmpImm { .. } | MInst::ShiftImm { .. }));
        assert!(matches!(b0[1], MInst::JmpCond { cond: CondCode::Nz, .. }));
    }

    #[test]
    fn keeps_addi_zero_when_jnz_follows_directly() {
        let mut f = mk_func(vec![
            (
                ".Lb0",
                vec![
                    MInst::AluImm {
                        op: AluOp::Add,
                        dst: Reg::Phys(0),
                        imm: 0,
                    },
                    MInst::JmpCond {
                        cond: CondCode::Nz,
                        label: ".Lb1".to_string(),
                    },
                ],
            ),
            (".Lb1", vec![MInst::Ret]),
        ]);
        run_peephole(&mut f);
        assert_eq!(f.blocks[0].insts.len(), 2);
        assert!(matches!(f.blocks[0].insts[0], MInst::AluImm { op: AluOp::Add, imm: 0, .. }));
    }

    #[test]
    fn keeps_cmpi_zero_when_carry_or_overflow_is_live_after_setz() {
        // `shl r0, 1` does not clear C; `cmpi r0, 0` clears C=0; `setz r1` reads Z; `cmovc` reads C!
        let mut f = mk_func(vec![(
            ".Lb0",
            vec![
                MInst::ShiftImm {
                    op: ShiftOp::Shl,
                    dst: Reg::Phys(0),
                    count: 1,
                },
                MInst::CmpImm {
                    lhs: Reg::Phys(0),
                    imm: 0,
                },
                MInst::SetCond {
                    cond: CondCode::Z,
                    dst: Reg::Phys(1),
                },
                MInst::Cmov {
                    cond: CondCode::C,
                    dst: Reg::Phys(2),
                    src: Reg::Phys(3),
                },
                MInst::Ret,
            ],
        )]);
        run_peephole(&mut f);
        assert!(
            f.blocks[0]
                .insts
                .iter()
                .any(|i| matches!(i, MInst::CmpImm { imm: 0, .. })),
            "cmpi r0, 0 must be preserved when C is read by subsequent cmovc: {:?}",
            f.blocks[0].insts
        );
    }

    #[test]
    fn keeps_cmp_before_jz_when_flags_are_live_on_fallthrough() {
        let mut f = mk_func(vec![
            (
                ".Lb0",
                vec![
                    MInst::Cmp {
                        lhs: Reg::Phys(0),
                        rhs: Reg::Phys(1),
                    },
                    MInst::JmpCond {
                        cond: CondCode::Z,
                        label: ".Lb1".to_string(),
                    },
                    MInst::SetCond {
                        cond: CondCode::L,
                        dst: Reg::Phys(2),
                    },
                    MInst::Ret,
                ],
            ),
            (".Lb1", vec![MInst::Ret]),
        ]);
        run_peephole(&mut f);
        assert!(
            matches!(f.blocks[0].insts[0], MInst::Cmp { .. }),
            "cmp+jz must not fold to jme when fallthrough reads L flag: {:?}",
            f.blocks[0].insts
        );
    }

    #[test]
    fn keeps_andi_ff_after_setcond_when_setnz_reads_z() {
        let mut f = mk_func(vec![(
            ".Lb0",
            vec![
                MInst::CmpImm {
                    lhs: Reg::Phys(0),
                    imm: 0,
                },
                MInst::SetCond {
                    cond: CondCode::Z,
                    dst: Reg::Phys(1),
                },
                MInst::AluImm {
                    op: AluOp::And,
                    dst: Reg::Phys(1),
                    imm: 0x00FF,
                },
                MInst::CmpImm {
                    lhs: Reg::Phys(1),
                    imm: 0,
                },
                MInst::SetCond {
                    cond: CondCode::Nz,
                    dst: Reg::Phys(2),
                },
                MInst::Ret,
            ],
        )]);
        run_peephole(&mut f);
        let b0 = &f.blocks[0].insts;
        // Must have a Z-flag producer between setz r1 and setnz r2!
        let pos_setz = b0
            .iter()
            .position(|i| matches!(i, MInst::SetCond { cond: CondCode::Z, .. }))
            .unwrap();
        let pos_setnz = b0
            .iter()
            .position(|i| matches!(i, MInst::SetCond { cond: CondCode::Nz, .. }))
            .unwrap();
        assert!(
            pos_setnz > pos_setz + 1,
            "must preserve Z-flag producer between setz and setnz: {:?}",
            b0
        );
    }

    #[test]
    fn cmov_does_not_clobber_block_reachable_via_empty_intervening_block() {
        // Construct a scenario where b1_empty is empty with an incoming jump from b_other,
        // sitting between b0 (`jz .Lb3`) and b2 (`mov r2, r3`).
        // Fixed-point thread_empty_blocks redirects .Lb1_empty -> .Lb2, making refs[.Lb2] == 1,
        // so cmov must NOT clear b2!
        let mut f = mk_func(vec![
            (
                ".Lb0",
                vec![
                    MInst::CmpImm {
                        lhs: Reg::Phys(0),
                        imm: 0,
                    },
                    MInst::JmpCond {
                        cond: CondCode::Z,
                        label: ".Lb3".to_string(),
                    },
                ],
            ),
            (
                ".Lb1_empty",
                vec![MInst::JmpLabel(".Lb2".to_string())],
            ),
            (
                ".Lb2",
                vec![MInst::Mov {
                    dst: Reg::Phys(2),
                    src: Reg::Phys(3),
                }],
            ),
            (
                ".Lb3",
                vec![
                    MInst::CmpImm {
                        lhs: Reg::Phys(4),
                        imm: 0,
                    },
                    MInst::JmpCond {
                        cond: CondCode::Nz,
                        label: ".Lb1_empty".to_string(),
                    },
                    MInst::Ret,
                ],
            ),
        ]);
        run_peephole(&mut f);
        // .Lb2's `mov r2, r3` must still exist because .Lb3 jumps to it!
        assert!(
            !f.blocks[2].insts.is_empty(),
            "b2 must NOT be cleared by cmov when reachable via redirected empty block: {:?}",
            f.blocks
        );
    }

    #[test]
    fn cmov_pattern2_respects_refs_on_empty_block_between_b1_and_b2() {
        // Direct unit test of run_cmov_if_conversion: empty block between b1 and b2 has a ref,
        // so Pattern 2 must NOT clear b2!
        let mut f = mk_func(vec![
            (
                ".Lb0",
                vec![
                    MInst::CmpImm {
                        lhs: Reg::Phys(0),
                        imm: 0,
                    },
                    MInst::JmpCond {
                        cond: CondCode::Z,
                        label: ".Lb2".to_string(),
                    },
                ],
            ),
            (
                ".Lb1",
                vec![
                    MInst::Mov {
                        dst: Reg::Phys(2),
                        src: Reg::Phys(3),
                    },
                    MInst::JmpLabel(".Lb3".to_string()),
                ],
            ),
            (".Lb_mid_empty", vec![]),
            (
                ".Lb2",
                vec![MInst::Mov {
                    dst: Reg::Phys(2),
                    src: Reg::Phys(4),
                }],
            ),
            (
                ".Lb3",
                vec![
                    MInst::CmpImm {
                        lhs: Reg::Phys(5),
                        imm: 0,
                    },
                    MInst::JmpCond {
                        cond: CondCode::Nz,
                        label: ".Lb_mid_empty".to_string(),
                    },
                    MInst::Ret,
                ],
            ),
        ]);
        run_cmov_if_conversion(&mut f);
        assert!(
            !f.blocks[3].insts.is_empty(),
            "Pattern 2 must NOT clear b2 when empty block between b1 and b2 has incoming refs: {:?}",
            f.blocks
        );
    }
}
