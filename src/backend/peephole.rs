use std::collections::HashMap;

use crate::backend::mir::*;

/// Safe machine-level peephole optimizer running after frame finalization.
/// Returns true iff `Z`/`N` flags produced right before `start` are definitely
/// overwritten (or discarded by call/ret) before any instruction can read them.
fn zn_flags_dead_from(insts: &[MInst], start: usize) -> bool {
    for inst in &insts[start..] {
        match inst {
            // Instructions that read flags (must not drop an earlier flag producer)
            MInst::JmpCond { .. }
            | MInst::SetCond { .. }
            | MInst::Cmov { .. }
            | MInst::InlineAsm(_) => return false,
            // Instructions that unconditionally overwrite Z and N without reading them
            MInst::Cmp { .. }
            | MInst::CmpImm { .. }
            | MInst::AluImm { .. }
            | MInst::Alu3 { .. }
            | MInst::ShiftImm { .. }
            | MInst::ShiftReg { .. }
            | MInst::Not { .. }
            | MInst::Neg { .. } => return true,
            // ABI: flags are not live across call/ret
            MInst::Call { .. } | MInst::Ret => return true,
            // Jumps to other blocks: conservatively assume flags might be live
            MInst::JmpLabel(_) | MInst::JmpReg(_) | MInst::JmpEq { .. } => return false,
            // Flag-preserving instructions: keep scanning
            _ => continue,
        }
    }
    false
}

pub fn run_peephole(func: &mut MFunc) {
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
                        i += 1;
                        changed = true;
                        continue;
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
                        if d1 == *d2 && d1 == *d3 && zn_flags_dead_from(&insts, i + 3) {
                            out.push(insts[i].clone());
                            i += 3;
                            changed = true;
                            continue;
                        }
                    }

                    // Redundant `alu/shift dst=rx; cmpi rx, 0; jz/jnz .L` or `setz/setnz ry` -> drop `cmpi rx, 0`
                    // (Every Chip16 ALU/shift/not/neg op updates Z strictly from result == 0.)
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
                        if consumes_z_only && adst == *lhs {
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
                    if let (
                        MInst::Cmp { lhs, rhs },
                        MInst::JmpCond {
                            cond: CondCode::Z,
                            label,
                        },
                    ) = (&insts[i], &insts[i + 1])
                    {
                        out.push(MInst::JmpEq {
                            lhs: *lhs,
                            rhs: *rhs,
                            label: label.clone(),
                        });
                        i += 2;
                        changed = true;
                        continue;
                    }

                    // Redundant zero-extension after `ldb` or `set<cc>` or `andi rx, 0x00ff`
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
                            && (producer_already_set_zn || zn_flags_dead_from(&insts, i + 2))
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

    // 2. Thread jumps over empty fallthrough blocks & drop redundant fallthrough jumps
    thread_empty_blocks(func);

    // 3. Cross-block if-conversion to Chip16 v2.0 `cmov<cc>` for tiny single-mov diamonds
    run_cmov_if_conversion(func);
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
                            *label = new_lbl.clone();
                        }
                    }
                    _ => {}
                }
            }
        }
        for jt in &mut func.jump_tables {
            for lbl in &mut jt.target_labels {
                if let Some(new_lbl) = redirect.get(lbl) {
                    *lbl = new_lbl.clone();
                }
            }
        }
    }

    // Drop trailing `jmp L` when `L` is the effective fallthrough block
    for b in 0..n - 1 {
        let fallthrough = func.blocks[effective_block(&func.blocks, b + 1)].label.clone();
        if matches!(func.blocks[b].insts.last(), Some(MInst::JmpLabel(l)) if *l == fallthrough) {
            func.blocks[b].insts.pop();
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

fn run_cmov_if_conversion(func: &mut MFunc) {
    if func.blocks.len() < 3 {
        return;
    }
    let refs = count_label_refs(func);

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
        let b1_refs = refs.get(&func.blocks[b1].label).copied().unwrap_or(0);
        if b1_refs != 0 {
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
        //   b2: mov dst, s2             (referenced ONLY by b's j<cond>)
        //   b3: L_b3: ...
        if b2 + 1 < func.blocks.len()
            && label == func.blocks[b2].label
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
                    func.blocks[b].insts.pop();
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
