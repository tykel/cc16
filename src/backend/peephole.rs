use crate::backend::mir::*;

/// Safe machine-level peephole optimizer running after frame finalization.
pub fn run_peephole(func: &mut MFunc) {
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

                    // Redundant `alu/shift dst=rx; cmpi rx, 0; jz/jnz .L` -> drop `cmpi rx, 0`
                    // (Every Chip16 ALU/shift op updates Z strictly from result == 0.)
                    let alu_sets_z_dst = match &insts[i] {
                        MInst::AluImm {
                            op: AluOp::Add | AluOp::Sub | AluOp::And | AluOp::Or | AluOp::Xor,
                            dst,
                            ..
                        }
                        | MInst::Alu3 {
                            op: AluOp::Add | AluOp::Sub | AluOp::And | AluOp::Or | AluOp::Xor,
                            dst,
                            ..
                        }
                        | MInst::ShiftImm { dst, .. } => Some(*dst),
                        _ => None,
                    };
                    if let (
                        Some(adst),
                        MInst::CmpImm { lhs, imm: 0 },
                        MInst::JmpCond {
                            cond: CondCode::Z | CondCode::Nz,
                            ..
                        },
                    ) = (alu_sets_z_dst, &insts[i + 1], &insts[i + 2])
                    {
                        if adst == *lhs {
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

                    // Redundant back-to-back zero-extension `andi rx, 0x00ff; andi rx, 0x00ff`
                    if let (
                        MInst::AluImm {
                            op: AluOp::And,
                            dst: d1,
                            imm: 0x00FF,
                        },
                        MInst::AluImm {
                            op: AluOp::And,
                            dst: d2,
                            imm: 0x00FF,
                        },
                    ) = (&insts[i], &insts[i + 1])
                    {
                        if d1 == d2 {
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
}
