use std::collections::{HashMap, HashSet};

use crate::frontend::sema::Linkage;
use crate::ir::*;
use crate::opt::cfg::replace_values;

const MAX_INLINE_INSTS: usize = 25;
const MAX_INLINE_HINT_INSTS: usize = 55;
const MAX_CALLEE_ALLOCA_BYTES: u16 = 64;

/// Function inlining with cycle detection, instruction + stack-frame cost budget,
/// and proper Phi predecessor repair when splitting caller blocks.
pub fn run_inline(module: &mut IrModule) -> bool {
    let mut any_changed = false;

    // Build call-count map for single-caller static boost
    let mut call_counts: HashMap<String, usize> = HashMap::new();
    let mut call_edges: HashMap<String, HashSet<String>> = HashMap::new();
    for f in &module.funcs {
        for bb in &f.blocks {
            for inst in &bb.insts {
                if let InstKind::Call {
                    callee: CallTarget::Direct(target),
                    ..
                } = &inst.kind
                {
                    *call_counts.entry(target.clone()).or_insert(0) += 1;
                    call_edges
                        .entry(f.name.clone())
                        .or_default()
                        .insert(target.clone());
                }
            }
        }
    }

    // Snapshot eligible callees
    let mut callees: HashMap<String, IrFunc> = HashMap::new();
    for f in &module.funcs {
        if is_inline_candidate(f, &call_counts, &call_edges) {
            callees.insert(f.name.clone(), f.clone());
        }
    }
    if callees.is_empty() {
        return false;
    }

    for f in &mut module.funcs {
        let mut inlined_count = 0usize;
        while inlined_count < 8 {
            let site = find_inline_site(f, &callees, &call_edges);
            let Some((bid, inst_idx, callee_name)) = site else {
                break;
            };
            let callee = callees[&callee_name].clone();
            inline_call_site(f, bid, inst_idx, &callee);
            any_changed = true;
            inlined_count += 1;
        }
    }

    any_changed
}

fn is_inline_candidate(
    f: &IrFunc,
    call_counts: &HashMap<String, usize>,
    call_edges: &HashMap<String, HashSet<String>>,
) -> bool {
    if f.is_variadic || f.name == "_main" || f.blocks.is_empty() || !f.blocks[0].phis.is_empty() {
        return false;
    }
    if can_reach(&f.name, &f.name, call_edges) {
        return false; // direct or mutual recursion
    }
    let total_alloca_bytes: u32 = f.allocas.iter().map(|a| a.size as u32).sum();
    if total_alloca_bytes > MAX_CALLEE_ALLOCA_BYTES as u32 {
        return false;
    }
    let mut inst_count = 0usize;
    for bb in &f.blocks {
        for inst in &bb.insts {
            if matches!(inst.kind, InstKind::InlineAsm(_) | InstKind::VaStart) {
                return false;
            }
            inst_count += 1;
        }
    }
    let single_internal =
        f.linkage == Linkage::Internal && call_counts.get(&f.name).copied().unwrap_or(0) == 1;
    let limit = if f.is_inline || single_internal {
        MAX_INLINE_HINT_INSTS
    } else {
        MAX_INLINE_INSTS
    };
    inst_count <= limit
}

fn can_reach(src: &str, dst: &str, edges: &HashMap<String, HashSet<String>>) -> bool {
    let mut visited = HashSet::new();
    let mut stack = Vec::new();
    if let Some(ns) = edges.get(src) {
        for n in ns {
            stack.push(n.as_str());
        }
    }
    while let Some(cur) = stack.pop() {
        if cur == dst {
            return true;
        }
        if visited.insert(cur) {
            if let Some(ns) = edges.get(cur) {
                for n in ns {
                    stack.push(n.as_str());
                }
            }
        }
    }
    false
}

fn find_inline_site(
    caller: &IrFunc,
    callees: &HashMap<String, IrFunc>,
    edges: &HashMap<String, HashSet<String>>,
) -> Option<(BlockId, usize, String)> {
    for bb in &caller.blocks {
        for (ii, inst) in bb.insts.iter().enumerate() {
            if let InstKind::Call {
                callee: CallTarget::Direct(target),
                args,
                variadic: false,
                sret,
                ..
            } = &inst.kind
            {
                if target != &caller.name && !can_reach(target, &caller.name, edges) {
                    if let Some(callee) = callees.get(target) {
                        if is_call_compatible(caller, inst.dst, args, *sret, callee) {
                            return Some((bb.id, ii, target.clone()));
                        }
                    }
                }
            }
        }
    }
    None
}

fn is_call_compatible(
    caller: &IrFunc,
    call_dst: Option<ValueId>,
    args: &[CallArg],
    sret: Option<(ValueId, u16)>,
    callee: &IrFunc,
) -> bool {
    if callee.sret_param.is_some() != sret.is_some() {
        return false;
    }
    if let Some((_, sz)) = sret {
        if callee.sret_size != Some(sz) {
            return false;
        }
    }
    if let Some(cd) = call_dst {
        if callee.ret_ty == IrType::Void
            || caller.val_ty(cd).is_8bit() != callee.ret_ty.is_8bit()
        {
            return false;
        }
    }
    if args.len() != callee.params.len() {
        return false;
    }
    for (arg, p) in args.iter().zip(&callee.params) {
        match (arg, p.byval_size) {
            (CallArg::ByVal { size, .. }, Some(psz)) => {
                if *size != psz {
                    return false;
                }
            }
            (CallArg::Scalar(v), None) => {
                if caller.val_ty(*v).is_8bit() != p.ty.is_8bit() {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

fn inline_call_site(caller: &mut IrFunc, call_bb: BlockId, call_idx: usize, callee: &IrFunc) {
    // 1. Split caller block `call_bb` into `call_bb` (before call) and `cont_bb` (after call)
    let call_inst = caller.block(call_bb).insts[call_idx].clone();
    let (call_args, call_sret) = match &call_inst.kind {
        InstKind::Call { args, sret, .. } => (args.clone(), *sret),
        _ => unreachable!(),
    };
    let tail_insts = caller.block_mut(call_bb).insts.split_off(call_idx + 1);
    caller.block_mut(call_bb).insts.pop(); // remove the Call itself
    let orig_term = std::mem::replace(&mut caller.block_mut(call_bb).term, Terminator::Unreachable);
    let orig_succs = orig_term.successors();

    let cont_bb = caller.new_block();
    caller.block_mut(cont_bb).insts = tail_insts;
    caller.block_mut(cont_bb).term = orig_term;

    // Repair Phi predecessor references in all original successors of `call_bb`: `call_bb` -> `cont_bb`!
    for succ in orig_succs {
        for phi in &mut caller.block_mut(succ).phis {
            for (p, _) in &mut phi.incoming {
                if *p == call_bb {
                    *p = cont_bb;
                }
            }
        }
    }

    // 2. Remap callee allocas into caller
    let mut alloca_map: HashMap<AllocaId, AllocaId> = HashMap::new();
    for a in &callee.allocas {
        let new_a = caller.add_alloca(a.size, a.align, a.scalar_ty, format!("inl_{}", a.name));
        alloca_map.insert(a.id, new_a);
    }

    // 3. Map callee values (params + sret + block phis/insts) into fresh caller ValueIds
    let mut val_map: HashMap<ValueId, ValueId> = HashMap::new();
    if let (Some(callee_sret), Some((caller_sret_ptr, _))) = (callee.sret_param, call_sret) {
        val_map.insert(callee_sret, caller_sret_ptr);
    }

    for (idx, p) in callee.params.iter().enumerate() {
        if let Some(arg) = call_args.get(idx) {
            match arg {
                CallArg::Scalar(v) => {
                    val_map.insert(p.val, *v);
                }
                CallArg::ByVal { ptr, size } => {
                    // Copy caller struct into a fresh local alloca so callee mutations don't alias caller
                    let copy_a = caller.add_alloca(*size, 2, None, "inl_byval".to_string());
                    let dst_ptr = caller.new_value(IrType::Ptr);
                    caller.block_mut(call_bb).insts.push(IrInst {
                        dst: Some(dst_ptr),
                        ty: IrType::Ptr,
                        kind: InstKind::StackAddr(copy_a),
                    });
                    caller.block_mut(call_bb).insts.push(IrInst {
                        dst: None,
                        ty: IrType::Void,
                        kind: InstKind::MemCpy {
                            dst: dst_ptr,
                            src: *ptr,
                            size: *size,
                        },
                    });
                    val_map.insert(p.val, dst_ptr);
                }
            }
        } else {
            let u = caller.new_value(p.ty);
            caller.block_mut(call_bb).insts.push(IrInst {
                dst: Some(u),
                ty: p.ty,
                kind: InstKind::Undef,
            });
            val_map.insert(p.val, u);
        }
    }

    // Create fresh blocks for every callee block
    let mut bb_map: HashMap<BlockId, BlockId> = HashMap::new();
    for bb in &callee.blocks {
        let nb = caller.new_block();
        bb_map.insert(bb.id, nb);
    }

    // Pre-allocate ValueIds for all callee phi/inst definitions
    for bb in &callee.blocks {
        for phi in &bb.phis {
            let nv = caller.new_value(phi.ty);
            val_map.insert(phi.dst, nv);
        }
        for inst in &bb.insts {
            if let Some(d) = inst.dst {
                let nv = caller.new_value(inst.ty);
                val_map.insert(d, nv);
            }
        }
    }

    // Jump from `call_bb` into cloned callee entry
    let callee_entry = bb_map[&BlockId(0)];
    caller.block_mut(call_bb).term = Terminator::Br(callee_entry);

    // 4. Clone callee blocks & collect return edges
    let mut ret_edges: Vec<(BlockId, Option<ValueId>)> = Vec::new();
    for bb in &callee.blocks {
        let new_bid = bb_map[&bb.id];
        let mut new_phis = Vec::with_capacity(bb.phis.len());
        for phi in &bb.phis {
            new_phis.push(PhiNode {
                dst: val_map[&phi.dst],
                ty: phi.ty,
                incoming: phi
                    .incoming
                    .iter()
                    .map(|&(p, v)| (bb_map[&p], val_map[&v]))
                    .collect(),
            });
        }
        let mut new_insts = Vec::with_capacity(bb.insts.len());
        for inst in &bb.insts {
            let mut cloned = inst.clone();
            cloned.dst = inst.dst.map(|d| val_map[&d]);
            cloned.remap_uses(|v| val_map[&v]);
            if let InstKind::StackAddr(aid) = &mut cloned.kind {
                *aid = alloca_map[aid];
            }
            new_insts.push(cloned);
        }
        let new_term = match &bb.term {
            Terminator::Br(t) => Terminator::Br(bb_map[t]),
            Terminator::CondBr {
                cond,
                then_bb,
                else_bb,
            } => Terminator::CondBr {
                cond: val_map[cond],
                then_bb: bb_map[then_bb],
                else_bb: bb_map[else_bb],
            },
            Terminator::Switch {
                val,
                default_bb,
                cases,
            } => Terminator::Switch {
                val: val_map[val],
                default_bb: bb_map[default_bb],
                cases: cases.iter().map(|&(k, b)| (k, bb_map[&b])).collect(),
            },
            Terminator::Ret(opt_v) => {
                ret_edges.push((new_bid, opt_v.map(|v| val_map[&v])));
                Terminator::Br(cont_bb)
            }
            Terminator::Unreachable => Terminator::Unreachable,
        };
        let target_bb = caller.block_mut(new_bid);
        target_bb.phis = new_phis;
        target_bb.insts = new_insts;
        target_bb.term = new_term;
    }

    // 5. Wire return value to caller's `call_inst.dst`
    if let Some(call_dst) = call_inst.dst {
        let mut ret_vals: Vec<(BlockId, ValueId)> = ret_edges
            .into_iter()
            .filter_map(|(b, ov)| ov.map(|v| (b, v)))
            .collect();
        if ret_vals.len() == 1 {
            let mut repl = HashMap::new();
            repl.insert(call_dst, ret_vals[0].1);
            replace_values(caller, &repl);
        } else if ret_vals.len() > 1 {
            let ty = caller.val_ty(call_dst);
            // Put phi at top of cont_bb
            caller.block_mut(cont_bb).phis.insert(
                0,
                PhiNode {
                    dst: call_dst,
                    ty,
                    incoming: std::mem::take(&mut ret_vals),
                },
            );
        } else {
            // Callee never returns (e.g. infinite loop); keep `call_dst` defined in unreachable `cont_bb`
            let ty = caller.val_ty(call_dst);
            caller.block_mut(cont_bb).insts.insert(
                0,
                IrInst {
                    dst: Some(call_dst),
                    ty,
                    kind: InstKind::Undef,
                },
            );
        }
    }
}
