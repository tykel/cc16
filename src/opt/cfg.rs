use std::collections::{HashMap, HashSet};

use crate::ir::dom::DomInfo;
use crate::ir::{BlockId, IrFunc, Terminator, ValueId};

/// Simplifies CFG: prunes unreachable blocks, folds trivial phis, threads jumps,
/// merges single-pred/single-succ blocks, and compacts BlockIds.
pub fn simplify_cfg(func: &mut IrFunc) -> bool {
    let mut changed = false;

    // 1. Fold trivial phis (`phi(x, x)` or `phi(x, self)` -> `x`)
    changed |= fold_trivial_phis(func);

    // 2. Fold CondBr with identical targets or trivial Switch -> Br
    for bb in &mut func.blocks {
        match &bb.term {
            Terminator::CondBr {
                then_bb, else_bb, ..
            } if then_bb == else_bb => {
                bb.term = Terminator::Br(*then_bb);
                changed = true;
            }
            Terminator::Switch {
                default_bb, cases, ..
            } if cases.iter().all(|&(_, b)| b == *default_bb) => {
                bb.term = Terminator::Br(*default_bb);
                changed = true;
            }
            _ => {}
        }
    }

    // 3. Remove unreachable blocks and compact BlockIds
    changed |= prune_unreachable(func);

    // 4. Merge linear chains: A -> B where A ends in Br(B), B has only pred A, B != bb0
    loop {
        let dom = DomInfo::compute(func);
        let mut merged_pair = None;
        for &a in &dom.rpo {
            if let Terminator::Br(b) = func.block(a).term {
                if b != a && b != BlockId(0) && dom.preds[&b].len() == 1 && dom.preds[&b][0] == a {
                    merged_pair = Some((a, b));
                    break;
                }
            }
        }
        let Some((a, b)) = merged_pair else {
            break;
        };
        // Substitute single-predecessor phis in B
        let mut repl: HashMap<ValueId, ValueId> = HashMap::new();
        for phi in &func.block(b).phis {
            if let Some(&(_, v)) = phi.incoming.iter().find(|&&(p, _)| p == a) {
                repl.insert(phi.dst, v);
            }
        }
        let b_insts = std::mem::take(&mut func.block_mut(b).insts);
        let b_term = std::mem::replace(&mut func.block_mut(b).term, Terminator::Unreachable);
        let b_succs = b_term.successors();
        func.block_mut(b).phis.clear();

        func.block_mut(a).insts.extend(b_insts);
        func.block_mut(a).term = b_term;

        // Update phi predecessor references in B's successors from B -> A
        for s in b_succs {
            for phi in &mut func.block_mut(s).phis {
                for (p, _) in &mut phi.incoming {
                    if *p == b {
                        *p = a;
                    }
                }
            }
        }

        if !repl.is_empty() {
            replace_values(func, &repl);
        }
        prune_unreachable(func);
        changed = true;
    }

    changed |= fold_trivial_phis(func);
    changed
}

pub fn prune_unreachable(func: &mut IrFunc) -> bool {
    let dom = DomInfo::compute(func);
    let reachable: HashSet<BlockId> = dom.rpo.iter().copied().collect();
    let preds_by_block: HashMap<BlockId, HashSet<BlockId>> = dom
        .preds
        .iter()
        .map(|(&b, ps)| (b, ps.iter().copied().collect()))
        .collect();
    if reachable.len() == func.blocks.len() {
        // Still strip any stale non-predecessor phi entries if present
        let mut stripped = false;
        for bb in &mut func.blocks {
            let valid_preds = preds_by_block.get(&bb.id);
            for phi in &mut bb.phis {
                let before = phi.incoming.len();
                phi.incoming
                    .retain(|(p, _)| valid_preds.map_or(false, |ps| ps.contains(p)));
                if phi.incoming.len() != before {
                    stripped = true;
                }
            }
        }
        return stripped;
    }

    let mut old_to_new: HashMap<BlockId, BlockId> = HashMap::new();
    let mut new_blocks = Vec::with_capacity(reachable.len());
    for bb in &func.blocks {
        if reachable.contains(&bb.id) {
            let new_id = BlockId(new_blocks.len() as u32);
            old_to_new.insert(bb.id, new_id);
            let mut cloned = bb.clone();
            cloned.id = new_id;
            new_blocks.push(cloned);
        }
    }

    let mut new_to_old: HashMap<BlockId, BlockId> = HashMap::with_capacity(old_to_new.len());
    for (&old, &new) in &old_to_new {
        new_to_old.insert(new, old);
    }

    for bb in &mut new_blocks {
        let old_bid = new_to_old[&bb.id];
        let valid_preds = preds_by_block.get(&old_bid);
        for phi in &mut bb.phis {
            phi.incoming
                .retain(|(p, _)| valid_preds.map_or(false, |ps| ps.contains(p)) && old_to_new.contains_key(p));
            for (p, _) in &mut phi.incoming {
                *p = old_to_new[p];
            }
        }
        match &mut bb.term {
            Terminator::Br(t) => *t = old_to_new[t],
            Terminator::CondBr {
                then_bb, else_bb, ..
            } => {
                *then_bb = old_to_new[then_bb];
                *else_bb = old_to_new[else_bb];
            }
            Terminator::Switch {
                default_bb, cases, ..
            } => {
                *default_bb = old_to_new[default_bb];
                for (_, t) in cases {
                    *t = old_to_new[t];
                }
            }
            Terminator::Ret(_) | Terminator::Unreachable => {}
        }
    }

    func.blocks = new_blocks;
    true
}

pub fn fold_trivial_phis(func: &mut IrFunc) -> bool {
    let mut any = false;
    loop {
        let mut repl: HashMap<ValueId, ValueId> = HashMap::new();
        for bb in &func.blocks {
            for phi in &bb.phis {
                let mut unique: Option<ValueId> = None;
                let mut trivial = true;
                for &(_, v) in &phi.incoming {
                    if v == phi.dst {
                        continue;
                    }
                    match unique {
                        None => unique = Some(v),
                        Some(u) if u == v => {}
                        Some(_) => {
                            trivial = false;
                            break;
                        }
                    }
                }
                if trivial {
                    if let Some(u) = unique {
                        // Resolve through `repl` to prevent deleting an entire mutual-phi cycle
                        let mut target = u;
                        let limit = repl.len();
                        let mut steps = 0;
                        while let Some(&next) = repl.get(&target) {
                            if next == target || steps >= limit {
                                break;
                            }
                            target = next;
                            steps += 1;
                        }
                        if target != phi.dst {
                            repl.insert(phi.dst, target);
                        }
                    }
                }
            }
        }
        if repl.is_empty() {
            break;
        }
        for bb in &mut func.blocks {
            bb.phis.retain(|p| !repl.contains_key(&p.dst));
        }
        replace_values(func, &repl);
        any = true;
    }
    any
}

pub fn replace_values(func: &mut IrFunc, repl: &HashMap<ValueId, ValueId>) {
    let limit = repl.len();
    let resolve = |mut v: ValueId| -> ValueId {
        let mut steps = 0;
        while let Some(&next) = repl.get(&v) {
            if next == v || steps >= limit {
                break;
            }
            v = next;
            steps += 1;
        }
        v
    };
    for bb in &mut func.blocks {
        for phi in &mut bb.phis {
            for (_, v) in &mut phi.incoming {
                *v = resolve(*v);
            }
        }
        for inst in &mut bb.insts {
            inst.remap_uses(&resolve);
        }
        bb.term.remap_uses(&resolve);
    }
}
