use std::collections::{HashMap, HashSet};

use crate::ir::dom::DomInfo;
use crate::ir::{BlockId, IrFunc, IrModule, ValueId};

pub fn verify_module(m: &IrModule) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    for f in &m.funcs {
        if let Err(es) = verify_func(f) {
            errors.extend(es);
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

pub fn verify_func(f: &IrFunc) -> Result<(), Vec<String>> {
    let mut errs = Vec::new();
    if f.blocks.is_empty() {
        errs.push(format!("func {}: has no basic blocks", f.name));
        return Err(errs);
    }

    let valid_blocks: HashSet<BlockId> = f.blocks.iter().map(|b| b.id).collect();
    for (idx, bb) in f.blocks.iter().enumerate() {
        if bb.id.0 as usize != idx {
            errs.push(format!(
                "func {}: block at index {} has id bb{}",
                f.name, idx, bb.id.0
            ));
        }
        for s in bb.term.successors() {
            if !valid_blocks.contains(&s) {
                errs.push(format!(
                    "func {}: bb{} branches to invalid target bb{}",
                    f.name, bb.id.0, s.0
                ));
            }
        }
    }

    let dom = DomInfo::compute(f);
    let reachable: HashSet<BlockId> = dom.rpo.iter().copied().collect();

    // Track where each ValueId is defined: (block, order_in_block)
    // Entry params/sret have order 0 in bb0; phis have order 1; inst i has order i + 2.
    let mut def_loc: HashMap<ValueId, (BlockId, usize)> = HashMap::new();
    if let Some(sp) = f.sret_param {
        def_loc.insert(sp, (BlockId(0), 0));
    }
    for p in &f.params {
        if def_loc.insert(p.val, (BlockId(0), 0)).is_some() {
            errs.push(format!("func {}: duplicate param %v{}", f.name, p.val.0));
        }
    }

    for &bid in &dom.rpo {
        let bb = f.block(bid);
        for phi in &bb.phis {
            if def_loc.insert(phi.dst, (bid, 1)).is_some() {
                errs.push(format!(
                    "func {}: duplicate definition of %v{} in bb{}",
                    f.name, phi.dst.0, bid.0
                ));
            }
            if phi.dst.0 as usize >= f.value_types.len() {
                errs.push(format!(
                    "func {}: %v{} out of value_types bounds",
                    f.name, phi.dst.0
                ));
            }
        }
        for (idx, inst) in bb.insts.iter().enumerate() {
            if let Some(dst) = inst.dst {
                if def_loc.insert(dst, (bid, idx + 2)).is_some() {
                    errs.push(format!(
                        "func {}: duplicate definition of %v{} in bb{}",
                        f.name, dst.0, bid.0
                    ));
                }
                if dst.0 as usize >= f.value_types.len() {
                    errs.push(format!(
                        "func {}: %v{} out of value_types bounds",
                        f.name, dst.0
                    ));
                }
            }
        }
    }

    // Verify all uses and phi predecessor consistency in reachable blocks
    for &bid in &dom.rpo {
        let bb = f.block(bid);
        let preds: HashSet<BlockId> = dom.preds[&bid].iter().copied().collect();

        for phi in &bb.phis {
            let mut seen_preds = HashSet::new();
            for &(pred, val) in &phi.incoming {
                if !reachable.contains(&pred) {
                    continue;
                }
                if !preds.contains(&pred) {
                    errs.push(format!(
                        "func {}: phi %v{} in bb{} lists non-predecessor bb{}",
                        f.name, phi.dst.0, bid.0, pred.0
                    ));
                }
                if !seen_preds.insert(pred) {
                    errs.push(format!(
                        "func {}: phi %v{} in bb{} has duplicate predecessor bb{}",
                        f.name, phi.dst.0, bid.0, pred.0
                    ));
                }
                match def_loc.get(&val) {
                    None => errs.push(format!(
                        "func {}: phi %v{} in bb{} uses undefined %v{}",
                        f.name, phi.dst.0, bid.0, val.0
                    )),
                    Some(&(def_bb, _)) => {
                        if !dom.dominates(def_bb, pred) {
                            errs.push(format!(
                                "func {}: phi %v{} incoming %v{} (def bb{}) does not dominate pred bb{}",
                                f.name, phi.dst.0, val.0, def_bb.0, pred.0
                            ));
                        }
                    }
                }
            }
            for &p in &preds {
                if !seen_preds.contains(&p) {
                    errs.push(format!(
                        "func {}: phi %v{} in bb{} missing predecessor bb{}",
                        f.name, phi.dst.0, bid.0, p.0
                    ));
                }
            }
        }

        let check_use = |use_v: ValueId, use_order: usize, errs: &mut Vec<String>| {
            match def_loc.get(&use_v) {
                None => errs.push(format!(
                    "func {}: bb{} uses undefined %v{}",
                    f.name, bid.0, use_v.0
                )),
                Some(&(def_bb, def_order)) => {
                    if def_bb == bid {
                        if def_order >= use_order {
                            errs.push(format!(
                                "func {}: bb{} uses %v{} before its definition",
                                f.name, bid.0, use_v.0
                            ));
                        }
                    } else if !dom.dominates(def_bb, bid) {
                        errs.push(format!(
                            "func {}: %v{} (def bb{}) does not dominate use in bb{}",
                            f.name, use_v.0, def_bb.0, bid.0
                        ));
                    }
                }
            }
        };

        for (idx, inst) in bb.insts.iter().enumerate() {
            inst.for_each_use(|u| check_use(u, idx + 2, &mut errs));
        }
        let term_order = bb.insts.len() + 2;
        bb.term.for_each_use(|u| check_use(u, term_order, &mut errs));
    }

    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs)
    }
}
