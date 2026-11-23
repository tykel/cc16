use std::collections::HashMap;

use crate::backend::mir::*;
use crate::frontend::types::align_up;
use crate::ir::AllocaId;

/// Finalizes the stack frame layout, resolves all symbolic `FrameAddr` slots,
/// expands fused flag pseudos (`CmpSet`, `CmpImmSet`, `DrwSet`, `CmpBr`, `CmpImmBr`,
/// `DrwBr`, `JumpTableBr`) *after* register allocation so no spill `ADDI` can corrupt `FLAGS`,
/// and inserts minimal prologue/epilogue (`PUSH`/`POP` callee-saved on hardware `SP`,
/// invariant `SUBI`/`ADDI RF, total_frame_size`).
pub fn finalize_frame(func: &mut MFunc) {
    // 1. Compute static invariant-RF frame layout:
    //    [RF + 0 .. out_size)                     : pre-allocated outgoing call args
    //    [RF + out_size .. out_size + locals)     : local allocas
    //    [RF + out_size + locals .. total_size)   : IRC spill slots (2 bytes each)
    //    [RF + total_size ..]                     : caller's outgoing args (incoming overflow/byval/varargs)
    // Collect only AllocaIds that are actually referenced by a surviving FrameAddr
    let mut used_allocas = std::collections::HashSet::new();
    for bb in &func.blocks {
        for inst in &bb.insts {
            if let MInst::FrameAddr {
                slot: SlotRef::Local(aid),
                ..
            } = inst
            {
                used_allocas.insert(*aid);
            }
        }
    }

    let mut cur: u16 = align_up(func.max_outgoing_bytes, 2);
    let mut local_offs: HashMap<AllocaId, u16> = HashMap::new();
    for &(aid, size, align) in &func.allocas {
        if !used_allocas.contains(&aid) {
            continue;
        }
        cur = align_up(cur, align.max(1));
        local_offs.insert(aid, cur);
        cur = cur.saturating_add(size.max(1));
    }
    cur = align_up(cur, 2);
    let spill_base = cur;
    cur = cur.saturating_add((func.num_spills as u16).saturating_mul(2));
    let total_frame_size = align_up(cur, 2);
    let va_start_off = total_frame_size.saturating_add(func.incoming_fixed_stack_bytes);

    let resolve_slot = |slot: SlotRef| -> u16 {
        match slot {
            SlotRef::Outgoing(off) => off,
            SlotRef::Local(aid) => local_offs[&aid],
            SlotRef::Spill(sid) => spill_base.saturating_add((sid as u16) * 2),
            SlotRef::Incoming(off) => total_frame_size.saturating_add(off),
            SlotRef::VaStart => va_start_off,
        }
    };

    let block_labels: Vec<String> = func.blocks.iter().map(|b| b.label.clone()).collect();
    let num_blocks = func.blocks.len();
    let callee_saved = func.used_callee_saved.clone();
    let mut next_local_lbl = 0usize;

    // Share a single epilogue block when a function has multiple returns and a
    // non-trivial epilogue (>= 3 instructions), saving ~20-32 bytes per extra return.
    let epil_insts = callee_saved.len() + usize::from(total_frame_size > 0) + 1;
    let ret_blocks: Vec<usize> = (0..num_blocks)
        .filter(|&b| matches!(func.blocks[b].term, MTerm::Ret { .. }))
        .collect();
    let shared_epil: Option<(usize, String)> = if ret_blocks.len() > 1 && epil_insts >= 3 {
        Some((*ret_blocks.last().unwrap(), format!("{}_epil", block_labels[0])))
    } else {
        None
    };

    for bidx in 0..num_blocks {
        let next_bb_idx = bidx + 1;
        let old_insts = std::mem::take(&mut func.blocks[bidx].insts);
        let term = std::mem::replace(&mut func.blocks[bidx].term, MTerm::Unreachable);
        let mut out = Vec::with_capacity(old_insts.len() + 8);

        // Prologue at start of entry block bb0
        if bidx == 0 {
            for &r in &callee_saved {
                out.push(MInst::Push(r));
            }
            if total_frame_size > 0 {
                out.push(MInst::SubRf(total_frame_size));
            }
        }

        // Expand instructions
        for inst in old_insts {
            match inst {
                MInst::FrameAddr { dst, slot } => {
                    let off = resolve_slot(slot);
                    out.push(MInst::Mov {
                        dst,
                        src: Reg::Phys(REG_RF),
                    });
                    if off > 0 {
                        out.push(MInst::AluImm {
                            op: AluOp::Add,
                            dst,
                            imm: off,
                        });
                    }
                }
                MInst::CmpSet {
                    pred,
                    dst,
                    lhs,
                    rhs,
                } => {
                    let done = format!("{}_s{}", func.blocks[bidx].label, next_local_lbl);
                    next_local_lbl += 1;
                    let cc = CondCode::from_icmp(pred);
                    out.push(MInst::Cmp { lhs, rhs });
                    out.push(MInst::Ldi { dst, imm: 1 });
                    out.push(MInst::JmpCond {
                        cond: cc,
                        label: done.clone(),
                    });
                    out.push(MInst::Ldi { dst, imm: 0 });
                    out.push(MInst::LocalLabel(done));
                }
                MInst::CmpImmSet {
                    pred,
                    dst,
                    lhs,
                    imm,
                } => {
                    let done = format!("{}_s{}", func.blocks[bidx].label, next_local_lbl);
                    next_local_lbl += 1;
                    let cc = CondCode::from_icmp(pred);
                    out.push(MInst::CmpImm { lhs, imm });
                    out.push(MInst::Ldi { dst, imm: 1 });
                    out.push(MInst::JmpCond {
                        cond: cc,
                        label: done.clone(),
                    });
                    out.push(MInst::Ldi { dst, imm: 0 });
                    out.push(MInst::LocalLabel(done));
                }
                MInst::DrwSet { dst, x, y, ptr } => {
                    let done = format!("{}_d{}", func.blocks[bidx].label, next_local_lbl);
                    next_local_lbl += 1;
                    out.push(MInst::Drw { x, y, ptr });
                    out.push(MInst::Ldi { dst, imm: 1 });
                    out.push(MInst::JmpCond {
                        cond: CondCode::C,
                        label: done.clone(),
                    });
                    out.push(MInst::Ldi { dst, imm: 0 });
                    out.push(MInst::LocalLabel(done));
                }
                other => out.push(other),
            }
        }

        // Expand terminator
        match term {
            MTerm::Br(t) => {
                if t != next_bb_idx {
                    out.push(MInst::JmpLabel(block_labels[t].clone()));
                }
            }
            MTerm::CmpBr {
                pred,
                lhs,
                rhs,
                true_bb,
                false_bb,
            } => {
                if true_bb == next_bb_idx {
                    // Fall through to true_bb: branch on inverted condition to false_bb!
                    let inv = pred.invert();
                    if inv == crate::ir::ICmpPred::Eq {
                        out.push(MInst::JmpEq {
                            lhs,
                            rhs,
                            label: block_labels[false_bb].clone(),
                        });
                    } else {
                        out.push(MInst::Cmp { lhs, rhs });
                        out.push(MInst::JmpCond {
                            cond: CondCode::from_icmp(inv),
                            label: block_labels[false_bb].clone(),
                        });
                    }
                } else {
                    if pred == crate::ir::ICmpPred::Eq {
                        out.push(MInst::JmpEq {
                            lhs,
                            rhs,
                            label: block_labels[true_bb].clone(),
                        });
                    } else {
                        out.push(MInst::Cmp { lhs, rhs });
                        out.push(MInst::JmpCond {
                            cond: CondCode::from_icmp(pred),
                            label: block_labels[true_bb].clone(),
                        });
                    }
                    if false_bb != next_bb_idx {
                        out.push(MInst::JmpLabel(block_labels[false_bb].clone()));
                    }
                }
            }
            MTerm::CmpImmBr {
                pred,
                lhs,
                imm,
                true_bb,
                false_bb,
            } => {
                out.push(MInst::CmpImm { lhs, imm });
                if true_bb == next_bb_idx {
                    out.push(MInst::JmpCond {
                        cond: CondCode::from_icmp(pred.invert()),
                        label: block_labels[false_bb].clone(),
                    });
                } else {
                    out.push(MInst::JmpCond {
                        cond: CondCode::from_icmp(pred),
                        label: block_labels[true_bb].clone(),
                    });
                    if false_bb != next_bb_idx {
                        out.push(MInst::JmpLabel(block_labels[false_bb].clone()));
                    }
                }
            }
            MTerm::DrwBr {
                x,
                y,
                ptr,
                hit_bb,
                miss_bb,
            } => {
                out.push(MInst::Drw { x, y, ptr });
                if hit_bb == next_bb_idx {
                    out.push(MInst::JmpCond {
                        cond: CondCode::Nc,
                        label: block_labels[miss_bb].clone(),
                    });
                } else {
                    out.push(MInst::JmpCond {
                        cond: CondCode::C,
                        label: block_labels[hit_bb].clone(),
                    });
                    if miss_bb != next_bb_idx {
                        out.push(MInst::JmpLabel(block_labels[miss_bb].clone()));
                    }
                }
            }
            MTerm::JumpTableBr {
                val,
                min_val,
                table_label,
                default_bb,
                targets,
                tmp1,
                tmp2,
            } => {
                out.push(MInst::Mov {
                    dst: tmp1,
                    src: val,
                });
                if min_val != 0 {
                    out.push(MInst::AluImm {
                        op: AluOp::Sub,
                        dst: tmp1,
                        imm: min_val,
                    });
                }
                out.push(MInst::CmpImm {
                    lhs: tmp1,
                    imm: targets.len() as u16,
                });
                out.push(MInst::JmpCond {
                    cond: CondCode::Ae,
                    label: block_labels[default_bb].clone(),
                });
                out.push(MInst::ShiftImm {
                    op: ShiftOp::Shl,
                    dst: tmp1,
                    count: 1,
                });
                out.push(MInst::LdiSym {
                    dst: tmp2,
                    sym: table_label,
                });
                out.push(MInst::Alu3 {
                    op: AluOp::Add,
                    dst: tmp1,
                    lhs: tmp1,
                    rhs: tmp2,
                });
                out.push(MInst::Ldm {
                    dst: tmp1,
                    addr: tmp1,
                    volatile: false,
                });
                out.push(MInst::JmpReg(tmp1));
            }
            MTerm::Ret { .. } => {
                if let Some((last_ret, ref epil_lbl)) = shared_epil {
                    if bidx != last_ret {
                        out.push(MInst::JmpLabel(epil_lbl.clone()));
                    } else {
                        out.push(MInst::LocalLabel(epil_lbl.clone()));
                        if total_frame_size > 0 {
                            out.push(MInst::AddRf(total_frame_size));
                        }
                        for &r in callee_saved.iter().rev() {
                            out.push(MInst::Pop(r));
                        }
                        out.push(MInst::Ret);
                    }
                } else {
                    if total_frame_size > 0 {
                        out.push(MInst::AddRf(total_frame_size));
                    }
                    for &r in callee_saved.iter().rev() {
                        out.push(MInst::Pop(r));
                    }
                    out.push(MInst::Ret);
                }
            }
            MTerm::Unreachable => {}
        }

        func.blocks[bidx].insts = out;
    }
}
