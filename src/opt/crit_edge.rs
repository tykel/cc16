use crate::ir::dom::DomInfo;
use crate::ir::{BlockId, IrFunc, Terminator};

/// Splits all critical edges (`pred` has >1 outgoing targets AND `succ` has >1 predecessors),
/// **including self-loops** (`B -> B` when `B` has >1 preds and >1 succs), keeping the IR
/// 100% valid SSA (`ir::verify` passes).
pub fn split_critical_edges(func: &mut IrFunc) -> bool {
    let dom = DomInfo::compute(func);
    let mut crit_edges: Vec<(BlockId, BlockId)> = Vec::new();

    for &pred in &dom.rpo {
        let succs = dom.succs.get(&pred).cloned().unwrap_or_default();
        if succs.len() <= 1 {
            continue;
        }
        for succ in succs {
            let pcount = dom.preds.get(&succ).map_or(0, |v| v.len());
            // Note: self-loop `pred == succ` with `succs.len() > 1` and `pcount > 1` is included!
            if pcount > 1 {
                crit_edges.push((pred, succ));
            }
        }
    }

    if crit_edges.is_empty() {
        return false;
    }

    for (pred, succ) in crit_edges {
        let split_bb = func.new_block();
        func.block_mut(split_bb).term = Terminator::Br(succ);

        // Redirect edge pred -> succ to pred -> split_bb
        func.block_mut(pred).term.replace_target(succ, split_bb);

        // Update all Phi nodes in `succ` referencing `pred` -> `split_bb`
        for phi in &mut func.block_mut(succ).phis {
            for (p, _) in &mut phi.incoming {
                if *p == pred {
                    *p = split_bb;
                }
            }
        }
    }

    true
}
