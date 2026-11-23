use std::collections::{HashMap, HashSet, VecDeque};

use crate::ir::*;

/// Worklist Dead Code Elimination + dead store-only alloca cleanup.
pub fn run_dce(func: &mut IrFunc) -> bool {
    let mut changed = false;

    // 1. Remove dead non-volatile stores to allocas that are NEVER read or escaped
    changed |= remove_write_only_allocas(func);

    // 2. Mark-and-sweep SSA value liveness
    #[derive(Clone, Copy)]
    enum DefSite {
        Phi(BlockId, usize),
        Inst(BlockId, usize),
    }
    let mut def_of: HashMap<ValueId, DefSite> = HashMap::new();
    let mut live_phis: HashSet<(BlockId, usize)> = HashSet::new();
    let mut live_insts: HashSet<(BlockId, usize)> = HashSet::new();
    let mut work: VecDeque<ValueId> = VecDeque::new();

    for bb in &func.blocks {
        for (pi, phi) in bb.phis.iter().enumerate() {
            def_of.insert(phi.dst, DefSite::Phi(bb.id, pi));
        }
        for (ii, inst) in bb.insts.iter().enumerate() {
            if let Some(d) = inst.dst {
                def_of.insert(d, DefSite::Inst(bb.id, ii));
            }
            if inst.has_side_effects() {
                live_insts.insert((bb.id, ii));
                inst.for_each_use(|v| work.push_back(v));
            }
        }
        bb.term.for_each_use(|v| work.push_back(v));
    }

    while let Some(v) = work.pop_front() {
        let Some(&site) = def_of.get(&v) else {
            continue;
        };
        match site {
            DefSite::Phi(bid, pi) => {
                if live_phis.insert((bid, pi)) {
                    for &(_, iv) in &func.block(bid).phis[pi].incoming {
                        work.push_back(iv);
                    }
                }
            }
            DefSite::Inst(bid, ii) => {
                if live_insts.insert((bid, ii)) {
                    func.block(bid).insts[ii].for_each_use(|u| work.push_back(u));
                }
            }
        }
    }

    for bb in &mut func.blocks {
        let bid = bb.id;
        let orig_p = bb.phis.len();
        let mut pi = 0;
        bb.phis.retain(|_| {
            let keep = live_phis.contains(&(bid, pi));
            pi += 1;
            keep
        });
        if bb.phis.len() != orig_p {
            changed = true;
        }

        let orig_i = bb.insts.len();
        let mut ii = 0;
        bb.insts.retain(|_| {
            let keep = live_insts.contains(&(bid, ii));
            ii += 1;
            keep
        });
        if bb.insts.len() != orig_i {
            changed = true;
        }
    }

    changed
}

fn remove_write_only_allocas(func: &mut IrFunc) -> bool {
    let mut addr_of: HashMap<ValueId, AllocaId> = HashMap::new();
    for bb in &func.blocks {
        for inst in &bb.insts {
            if let (Some(d), InstKind::StackAddr(aid)) = (inst.dst, &inst.kind) {
                addr_of.insert(d, *aid);
            }
        }
    }

    let mut read_or_escaped: HashSet<AllocaId> = HashSet::new();
    for bb in &func.blocks {
        for phi in &bb.phis {
            for &(_, v) in &phi.incoming {
                if let Some(&a) = addr_of.get(&v) {
                    read_or_escaped.insert(a);
                }
            }
        }
        for inst in &bb.insts {
            match &inst.kind {
                InstKind::Store {
                    ptr, val, volatile, ..
                } => {
                    if let Some(&a) = addr_of.get(val) {
                        read_or_escaped.insert(a);
                    }
                    if *volatile {
                        if let Some(&a) = addr_of.get(ptr) {
                            read_or_escaped.insert(a);
                        }
                    }
                }
                InstKind::MemSet { .. } => {
                    // MemSet only writes; doesn't read or escape
                }
                _ => {
                    inst.for_each_use(|v| {
                        if let Some(&a) = addr_of.get(&v) {
                            read_or_escaped.insert(a);
                        }
                    });
                }
            }
        }
        bb.term.for_each_use(|v| {
            if let Some(&a) = addr_of.get(&v) {
                read_or_escaped.insert(a);
            }
        });
    }

    let mut changed = false;
    for bb in &mut func.blocks {
        let before = bb.insts.len();
        bb.insts.retain(|inst| match &inst.kind {
            InstKind::Store {
                ptr, volatile: false, ..
            } => !addr_of
                .get(ptr)
                .map_or(false, |a| !read_or_escaped.contains(a)),
            InstKind::MemSet { dst, .. } => !addr_of
                .get(dst)
                .map_or(false, |a| !read_or_escaped.contains(a)),
            _ => true,
        });
        if bb.insts.len() != before {
            changed = true;
        }
    }
    changed
}
