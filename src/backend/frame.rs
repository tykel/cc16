use std::collections::HashMap;

use crate::backend::mir::*;
use crate::frontend::types::align_up;
use crate::ir::AllocaId;

/// Finalizes the stack frame layout, resolves all symbolic `FrameAddr` / `LoadFrame` / `StoreFrame`
/// slots to `RF + offset`, expands fused flag pseudos (`CmpSet`, `CmpImmSet`, `DrwSet`, `RectSet`,
/// `CmpBr`, `CmpImmBr`, `DrwBr`, `RectBr`, `JumpTableBr`) using Chip16 v2.0 `set<cc>` after
/// register allocation, and inserts minimal prologue/epilogue (`PUSH`/`POP` callee-saved on
/// hardware `SP`, invariant `SUBI`/`ADDI RF, total_frame_size`).
pub fn finalize_frame(func: &mut MFunc) {
    // 1. Compute static invariant-RF frame layout:
    //    [RF + 0 .. out_size)                     : pre-allocated outgoing call args
    //    [RF + out_size .. out_size + locals)     : local allocas
    //    [RF + out_size + locals .. total_size)   : IRC spill slots (2 bytes each)
    //    [RF + total_size ..]                     : caller's outgoing args (incoming overflow/byval/varargs)
    let mut used_allocas = std::collections::HashSet::new();
    for bb in &func.blocks {
        for inst in &bb.insts {
            match inst {
                MInst::FrameAddr {
                    slot: SlotRef::Local(aid),
                    ..
                }
                | MInst::LoadFrame {
                    slot: SlotRef::Local(aid),
                    ..
                }
                | MInst::StoreFrame {
                    slot: SlotRef::Local(aid),
                    ..
                } => {
                    used_allocas.insert(*aid);
                }
                _ => {}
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
                MInst::LoadFrame {
                    dst,
                    slot,
                    offset,
                    kind,
                    volatile,
                } => {
                    let total_off = resolve_slot(slot).wrapping_add(offset);
                    out.push(MInst::LoadReg {
                        dst,
                        base: Reg::Phys(REG_RF),
                        offset: total_off,
                        kind,
                        volatile,
                    });
                }
                MInst::StoreFrame {
                    val,
                    slot,
                    offset,
                    is_byte,
                    volatile,
                } => {
                    let total_off = resolve_slot(slot).wrapping_add(offset);
                    out.push(MInst::StoreReg {
                        val,
                        base: Reg::Phys(REG_RF),
                        offset: total_off,
                        is_byte,
                        volatile,
                    });
                }
                MInst::CmpSet {
                    pred,
                    dst,
                    lhs,
                    rhs,
                } => {
                    let cc = CondCode::from_icmp(pred);
                    out.push(MInst::Cmp { lhs, rhs });
                    out.push(MInst::SetCond { cond: cc, dst });
                }
                MInst::CmpImmSet {
                    pred,
                    dst,
                    lhs,
                    imm,
                } => {
                    let cc = CondCode::from_icmp(pred);
                    out.push(MInst::CmpImm { lhs, imm });
                    out.push(MInst::SetCond { cond: cc, dst });
                }
                MInst::DrwSet { dst, x, y, ptr } => {
                    out.push(MInst::Drw { x, y, ptr });
                    out.push(MInst::SetCond {
                        cond: CondCode::C,
                        dst,
                    });
                }
                MInst::RectSet { dst, x, y, color } => {
                    out.push(MInst::Rect { x, y, color });
                    out.push(MInst::SetCond {
                        cond: CondCode::C,
                        dst,
                    });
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
            MTerm::RectBr {
                x,
                y,
                color,
                hit_bb,
                miss_bb,
            } => {
                out.push(MInst::Rect { x, y, color });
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
                out.push(MInst::LoadReg {
                    dst: tmp1,
                    base: tmp1,
                    offset: 0,
                    kind: LoadKind::Word,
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
