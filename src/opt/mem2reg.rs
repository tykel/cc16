use std::collections::{HashMap, HashSet, VecDeque};

use crate::ir::dom::DomInfo;
use crate::ir::*;
use crate::opt::cfg::{fold_trivial_phis, replace_values};

/// Cytron et al. SSA construction (`mem2reg`): promotes non-address-taken,
/// non-volatile scalar `Alloca`s into SSA virtual values and minimal `Phi` nodes.
pub fn run_mem2reg(func: &mut IrFunc) -> bool {
    let dom = DomInfo::compute(func);

    // 1. Identify which ValueIds are `StackAddr(aid)` and check all uses
    let mut addr_of_val: HashMap<ValueId, AllocaId> = HashMap::new();
    for bb in &func.blocks {
        for inst in &bb.insts {
            if let (Some(dst), InstKind::StackAddr(aid)) = (inst.dst, &inst.kind) {
                addr_of_val.insert(dst, *aid);
            }
        }
    }

    let used_allocas: HashSet<AllocaId> = addr_of_val.values().copied().collect();
    let mut promotable: HashSet<AllocaId> = func
        .allocas
        .iter()
        .filter(|a| a.scalar_ty.is_some() && used_allocas.contains(&a.id))
        .map(|a| a.id)
        .collect();

    let scalar_ty_of: HashMap<AllocaId, IrType> = func
        .allocas
        .iter()
        .filter_map(|a| a.scalar_ty.map(|t| (a.id, t)))
        .collect();

    // Disqualify any alloca whose StackAddr escapes or is used by volatile/mismatched ops
    for bb in &func.blocks {
        for phi in &bb.phis {
            for &(_, v) in &phi.incoming {
                if let Some(&aid) = addr_of_val.get(&v) {
                    promotable.remove(&aid);
                }
            }
        }
        for inst in &bb.insts {
            match &inst.kind {
                InstKind::Load { ptr, ty, volatile } => {
                    if let Some(&aid) = addr_of_val.get(ptr) {
                        if *volatile || scalar_ty_of.get(&aid) != Some(ty) {
                            promotable.remove(&aid);
                        }
                    }
                }
                InstKind::Store {
                    ptr,
                    val,
                    ty,
                    volatile,
                } => {
                    // Storing the address itself escapes it!
                    if let Some(&aid) = addr_of_val.get(val) {
                        promotable.remove(&aid);
                    }
                    if let Some(&aid) = addr_of_val.get(ptr) {
                        if *volatile
                            || scalar_ty_of.get(&aid) != Some(ty)
                            || func.val_ty(*val).is_8bit() != ty.is_8bit()
                        {
                            promotable.remove(&aid);
                        }
                    }
                }
                _ => {
                    inst.for_each_use(|v| {
                        if let Some(&aid) = addr_of_val.get(&v) {
                            promotable.remove(&aid);
                        }
                    });
                }
            }
        }
        bb.term.for_each_use(|v| {
            if let Some(&aid) = addr_of_val.get(&v) {
                promotable.remove(&aid);
            }
        });
    }

    if promotable.is_empty() {
        return false;
    }

    // 2. Collect defining blocks (blocks with Store to each promotable alloca)
    let mut def_blocks: HashMap<AllocaId, HashSet<BlockId>> = HashMap::new();
    for &bid in &dom.rpo {
        for inst in &func.block(bid).insts {
            if let InstKind::Store { ptr, .. } = &inst.kind {
                if let Some(&aid) = addr_of_val.get(ptr) {
                    if promotable.contains(&aid) {
                        def_blocks.entry(aid).or_default().insert(bid);
                    }
                }
            }
        }
    }

    // 3. Insert Phi nodes at Iterated Dominance Frontiers
    // Track which phi belongs to which AllocaId: `phi_alloca[phi_dst] = aid`
    let mut phi_alloca: HashMap<ValueId, AllocaId> = HashMap::new();
    let mut sorted_allocas: Vec<AllocaId> = promotable.iter().copied().collect();
    sorted_allocas.sort();

    for aid in &sorted_allocas {
        let ty = scalar_ty_of[aid];
        let mut defs: Vec<BlockId> = def_blocks
            .get(aid)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        defs.sort();
        let mut work: VecDeque<BlockId> = defs.into_iter().collect();
        let mut in_work: HashSet<BlockId> = work.iter().copied().collect();
        let mut has_phi: HashSet<BlockId> = HashSet::new();

        while let Some(b) = work.pop_front() {
            if let Some(df) = dom.frontiers.get(&b) {
                for &y in df {
                    if has_phi.insert(y) {
                        let dst = func.new_value(ty);
                        func.block_mut(y).phis.push(PhiNode {
                            dst,
                            ty,
                            incoming: Vec::new(),
                        });
                        phi_alloca.insert(dst, *aid);
                        if in_work.insert(y) {
                            work.push_back(y);
                        }
                    }
                }
            }
        }
    }

    // 4. Dominator-tree DFS renaming
    let mut stacks: HashMap<AllocaId, Vec<ValueId>> = HashMap::new();
    let mut undef_cache: HashMap<IrType, ValueId> = HashMap::new();
    let mut repl: HashMap<ValueId, ValueId> = HashMap::new();
    let mut entry_undefs: Vec<IrInst> = Vec::new();

    rename_dfs(
        BlockId(0),
        func,
        &dom,
        &promotable,
        &addr_of_val,
        &scalar_ty_of,
        &phi_alloca,
        &mut stacks,
        &mut undef_cache,
        &mut entry_undefs,
        &mut repl,
    );

    // Prepend any needed Undef definitions to entry block bb0 so they dominate everything
    if !entry_undefs.is_empty() {
        let mut new_insts = entry_undefs;
        new_insts.extend(std::mem::take(&mut func.block_mut(BlockId(0)).insts));
        func.block_mut(BlockId(0)).insts = new_insts;
    }

    // Remove promoted loads, stores, and StackAddr instructions
    for bb in &mut func.blocks {
        bb.insts.retain(|inst| match &inst.kind {
            InstKind::StackAddr(aid) => !promotable.contains(aid),
            InstKind::Load { ptr, .. } | InstKind::Store { ptr, .. } => {
                !addr_of_val
                    .get(ptr)
                    .map_or(false, |aid| promotable.contains(aid))
            }
            _ => true,
        });
    }

    replace_values(func, &repl);
    fold_trivial_phis(func);

    // Clear promoted allocas' scalar_ty/size (actually remove unused allocas in DCE)
    true
}

#[allow(clippy::too_many_arguments)]
fn rename_dfs(
    bid: BlockId,
    func: &mut IrFunc,
    dom: &DomInfo,
    promotable: &HashSet<AllocaId>,
    addr_of_val: &HashMap<ValueId, AllocaId>,
    scalar_ty_of: &HashMap<AllocaId, IrType>,
    phi_alloca: &HashMap<ValueId, AllocaId>,
    stacks: &mut HashMap<AllocaId, Vec<ValueId>>,
    undef_cache: &mut HashMap<IrType, ValueId>,
    entry_undefs: &mut Vec<IrInst>,
    repl: &mut HashMap<ValueId, ValueId>,
) {
    let mut pushed: Vec<AllocaId> = Vec::new();

    // Record phi definitions for promoted allocas
    let phi_defs: Vec<(ValueId, AllocaId)> = func
        .block(bid)
        .phis
        .iter()
        .filter_map(|p| phi_alloca.get(&p.dst).map(|&a| (p.dst, a)))
        .collect();
    for (dst, aid) in phi_defs {
        stacks.entry(aid).or_default().push(dst);
        pushed.push(aid);
    }

    // Walk instructions in block
    let insts_snapshot: Vec<IrInst> = func.block(bid).insts.clone();
    for inst in &insts_snapshot {
        match &inst.kind {
            InstKind::Load { ptr, .. } => {
                if let Some(&aid) = addr_of_val.get(ptr) {
                    if promotable.contains(&aid) {
                        let val = current_val(
                            aid,
                            func,
                            scalar_ty_of,
                            stacks,
                            undef_cache,
                            entry_undefs,
                        );
                        if let Some(dst) = inst.dst {
                            repl.insert(dst, val);
                        }
                    }
                }
            }
            InstKind::Store { ptr, val, .. } => {
                if let Some(&aid) = addr_of_val.get(ptr) {
                    if promotable.contains(&aid) {
                        let resolved = resolve_in_map(*val, repl);
                        stacks.entry(aid).or_default().push(resolved);
                        pushed.push(aid);
                    }
                }
            }
            _ => {}
        }
    }

    // Populate incoming edges for promoted phis in CFG successors
    let succs = dom.succs.get(&bid).cloned().unwrap_or_default();
    for s in succs {
        let phi_targets: Vec<(usize, AllocaId)> = func
            .block(s)
            .phis
            .iter()
            .enumerate()
            .filter_map(|(i, p)| phi_alloca.get(&p.dst).map(|&a| (i, a)))
            .collect();
        for (pidx, aid) in phi_targets {
            let val = current_val(aid, func, scalar_ty_of, stacks, undef_cache, entry_undefs);
            func.block_mut(s).phis[pidx].incoming.push((bid, val));
        }
    }

    // Recurse on dominator-tree children
    let children = dom.dom_children.get(&bid).cloned().unwrap_or_default();
    for ch in children {
        rename_dfs(
            ch,
            func,
            dom,
            promotable,
            addr_of_val,
            scalar_ty_of,
            phi_alloca,
            stacks,
            undef_cache,
            entry_undefs,
            repl,
        );
    }

    // Restore stacks
    for aid in pushed {
        if let Some(st) = stacks.get_mut(&aid) {
            st.pop();
        }
    }
}

fn current_val(
    aid: AllocaId,
    func: &mut IrFunc,
    scalar_ty_of: &HashMap<AllocaId, IrType>,
    stacks: &HashMap<AllocaId, Vec<ValueId>>,
    undef_cache: &mut HashMap<IrType, ValueId>,
    entry_undefs: &mut Vec<IrInst>,
) -> ValueId {
    if let Some(v) = stacks.get(&aid).and_then(|s| s.last().copied()) {
        return v;
    }
    let ty = scalar_ty_of[&aid];
    if let Some(&u) = undef_cache.get(&ty) {
        return u;
    }
    let dst = func.new_value(ty);
    entry_undefs.push(IrInst {
        dst: Some(dst),
        ty,
        kind: InstKind::Undef,
    });
    undef_cache.insert(ty, dst);
    dst
}

fn resolve_in_map(mut v: ValueId, repl: &HashMap<ValueId, ValueId>) -> ValueId {
    let limit = repl.len();
    let mut steps = 0;
    while let Some(&n) = repl.get(&v) {
        if n == v || steps >= limit {
            break;
        }
        v = n;
        steps += 1;
    }
    v
}
