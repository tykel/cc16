use std::collections::{HashMap, HashSet};

use crate::ir::dom::{DomInfo, NaturalLoop};
use crate::ir::*;

/// Loop-Invariant Code Motion (LICM):
/// - Ensures a dedicated preheader for each natural loop (properly splitting header Phis).
/// - Hoists provably safe loop-invariant computations (never trapping div/rem with unknown
///   divisor, never speculative conditional loads, never aliasing loads or side-effecting ops).
pub fn run_licm(func: &mut IrFunc) -> bool {
    let mut any_changed = false;

    // Collect known nonzero constants for safe div/rem hoisting checks
    let mut consts: HashMap<ValueId, u16> = HashMap::new();
    for bb in &func.blocks {
        for inst in &bb.insts {
            if let (Some(dst), InstKind::Const(c)) = (inst.dst, &inst.kind) {
                consts.insert(dst, *c);
            }
        }
    }

    // Recompute DomInfo and natural loops before each loop so outer loops always
    // see newly inserted inner-loop preheaders inside their `lp.body`!
    let mut visited_headers: HashSet<BlockId> = HashSet::new();
    loop {
        let cur_dom = DomInfo::compute(func);
        let loops = cur_dom.find_natural_loops();
        let Some(lp) = loops
            .into_iter()
            .find(|l| l.header != BlockId(0) && !visited_headers.contains(&l.header))
        else {
            break;
        };
        visited_headers.insert(lp.header);
        // Check if loop has any memory writes
        let loop_writes_mem = lp.body.iter().any(|&b| {
            func.block(b)
                .insts
                .iter()
                .any(|inst| inst.writes_memory())
        });

        // Values defined inside the loop body
        let mut defined_in_loop: HashSet<ValueId> = HashSet::new();
        for &b in &lp.body {
            let bb = func.block(b);
            for phi in &bb.phis {
                defined_in_loop.insert(phi.dst);
            }
            for inst in &bb.insts {
                if let Some(d) = inst.dst {
                    defined_in_loop.insert(d);
                }
            }
        }

        // Find blocks in the loop that execute unconditionally on every entry
        // (i.e., dominate all latches, or are the header itself).
        // Actually, for speculative-load safety, a block executes unconditionally on loop entry
        // if `b == lp.header` (since header always executes on entry!).
        let mut to_hoist: Vec<(BlockId, usize)> = Vec::new();
        let mut invariant_vals: HashSet<ValueId> = HashSet::new();

        // Fixed-point search for invariant instructions in RPO order inside the loop
        let loop_rpo: Vec<BlockId> = cur_dom
            .rpo
            .iter()
            .copied()
            .filter(|b| lp.body.contains(b))
            .collect();

        loop {
            let mut found_new = false;
            for &b in &loop_rpo {
                let bb = func.block(b);
                for (ii, inst) in bb.insts.iter().enumerate() {
                    let Some(dst) = inst.dst else {
                        continue;
                    };
                    if invariant_vals.contains(&dst) {
                        continue;
                    }
                    if !is_hoistable(inst, b == lp.header, loop_writes_mem, &consts) {
                        continue;
                    }
                    let mut all_inv = true;
                    inst.for_each_use(|u| {
                        if defined_in_loop.contains(&u) && !invariant_vals.contains(&u) {
                            all_inv = false;
                        }
                    });
                    if all_inv {
                        invariant_vals.insert(dst);
                        to_hoist.push((b, ii));
                        found_new = true;
                    }
                }
            }
            if !found_new {
                break;
            }
        }

        if to_hoist.is_empty() {
            continue;
        }

        let Some(preheader) = ensure_preheader(func, &lp, &cur_dom) else {
            continue;
        };

        // Extract hoisted instructions in discovery order (respects def-before-use!)
        let hoist_set: HashSet<(BlockId, usize)> = to_hoist.iter().copied().collect();
        let mut hoisted_insts = Vec::with_capacity(to_hoist.len());
        for &(b, ii) in &to_hoist {
            hoisted_insts.push(func.block(b).insts[ii].clone());
        }
        // Remove from original blocks
        let mut by_block: HashMap<BlockId, HashSet<usize>> = HashMap::new();
        for (b, ii) in hoist_set {
            by_block.entry(b).or_default().insert(ii);
        }
        for (b, indices) in by_block {
            let mut idx = 0;
            func.block_mut(b).insts.retain(|_| {
                let keep = !indices.contains(&idx);
                idx += 1;
                keep
            });
        }
        func.block_mut(preheader).insts.extend(hoisted_insts);
        any_changed = true;
    }

    any_changed
}

fn is_hoistable(
    inst: &IrInst,
    in_header: bool,
    loop_writes_mem: bool,
    consts: &HashMap<ValueId, u16>,
) -> bool {
    match &inst.kind {
        InstKind::Const(_)
        | InstKind::GlobalAddr(_)
        | InstKind::StackAddr(_)
        | InstKind::UnaryOp { .. }
        | InstKind::ICmp { .. }
        | InstKind::ZExt { .. }
        | InstKind::SExt { .. }
        | InstKind::Trunc { .. }
        | InstKind::BoolNorm { .. } => true,
        InstKind::BinOp { op, rhs, .. } => {
            if !op.may_trap() {
                true
            } else {
                // Only hoist div/rem if divisor is known non-zero constant (and not -1 for signed!)
                match consts.get(rhs).copied() {
                    Some(0) | None => false,
                    Some(0xFFFF) if matches!(op, IrBinOp::SDiv | IrBinOp::SRem) => false,
                    Some(_) => true,
                }
            }
        }
        InstKind::Load { volatile, .. } => !volatile && in_header && !loop_writes_mem,
        _ => false,
    }
}

/// Ensures a dedicated preheader block whose sole successor is `lp.header` and which
/// receives all outside-loop predecessors of `lp.header`. Properly splits header Phis.
fn ensure_preheader(func: &mut IrFunc, lp: &NaturalLoop, dom: &DomInfo) -> Option<BlockId> {
    let outside_preds: Vec<BlockId> = dom.preds[&lp.header]
        .iter()
        .copied()
        .filter(|p| !lp.body.contains(p))
        .collect();
    if outside_preds.is_empty() {
        return None;
    }

    // Reuse existing dedicated preheader if there is exactly 1 outside pred ending in Br(header)
    if outside_preds.len() == 1 {
        let p = outside_preds[0];
        if matches!(func.block(p).term, Terminator::Br(t) if t == lp.header) {
            return Some(p);
        }
    }

    // Create a new preheader block
    let ph = func.new_block();
    func.block_mut(ph).term = Terminator::Br(lp.header);

    // Redirect all outside predecessors from header -> preheader
    let outside_set: HashSet<BlockId> = outside_preds.iter().copied().collect();
    for &p in &outside_preds {
        func.block_mut(p).term.replace_target(lp.header, ph);
    }

    // Split header Phis: outside entries move into preheader (either directly if 1 pred, or a new preheader Phi)
    let mut ph_phis = Vec::new();
    let header_phis = std::mem::take(&mut func.block_mut(lp.header).phis);
    let mut new_header_phis = Vec::with_capacity(header_phis.len());

    for mut phi in header_phis {
        let mut out_inc = Vec::new();
        let mut in_inc = Vec::new();
        for (pred, val) in phi.incoming.drain(..) {
            if outside_set.contains(&pred) {
                out_inc.push((pred, val));
            } else {
                in_inc.push((pred, val));
            }
        }
        if out_inc.len() == 1 {
            in_inc.push((ph, out_inc[0].1));
        } else if out_inc.len() > 1 {
            let ph_dst = func.new_value(phi.ty);
            ph_phis.push(PhiNode {
                dst: ph_dst,
                ty: phi.ty,
                incoming: out_inc,
            });
            in_inc.push((ph, ph_dst));
        }
        phi.incoming = in_inc;
        new_header_phis.push(phi);
    }

    func.block_mut(ph).phis = ph_phis;
    func.block_mut(lp.header).phis = new_header_phis;
    Some(ph)
}
