pub mod cfg;
pub mod crit_edge;
pub mod dce;
pub mod gvn;
pub mod inline;
pub mod licm;
pub mod mem2reg;
pub mod sccp;

use std::collections::{HashMap, HashSet};

use crate::cli::OptLevel;
use crate::frontend::sema::{GlobalInit, InitChunk, Linkage};
#[cfg(debug_assertions)]
use crate::ir::verify::verify_module;
use crate::ir::{CallTarget, InstKind, IrModule};

/// Removes `Linkage::Internal` functions unreachable from external functions or
/// global initializers (e.g., unused `static inline` header helpers or static
/// functions fully inlined into all their callers).
fn prune_dead_internal_funcs(module: &mut IrModule) {
    let name_to_idx: HashMap<String, usize> = module
        .funcs
        .iter()
        .enumerate()
        .map(|(i, f)| (f.name.clone(), i))
        .collect();

    let mut reachable: HashSet<usize> = HashSet::new();
    let mut worklist: Vec<usize> = Vec::new();

    for (i, f) in module.funcs.iter().enumerate() {
        if f.linkage != Linkage::Internal || f.name == "_main" {
            if reachable.insert(i) {
                worklist.push(i);
            }
        }
    }
    for g in &module.globals {
        if let GlobalInit::Data(chunks) = &g.init {
            for ch in chunks {
                if let InitChunk::Reloc { sym, .. } = ch {
                    if let Some(&idx) = name_to_idx.get(sym) {
                        if reachable.insert(idx) {
                            worklist.push(idx);
                        }
                    }
                }
            }
        }
    }

    while let Some(fi) = worklist.pop() {
        for bb in &module.funcs[fi].blocks {
            for inst in &bb.insts {
                match &inst.kind {
                    InstKind::Call {
                        callee: CallTarget::Direct(sym),
                        ..
                    }
                    | InstKind::GlobalAddr(sym) => {
                        if let Some(&idx) = name_to_idx.get(sym) {
                            if reachable.insert(idx) {
                                worklist.push(idx);
                            }
                        }
                    }
                    InstKind::MemCpy { size, .. } if *size > 8 => {
                        if let Some(&idx) = name_to_idx.get("_memcpy") {
                            if reachable.insert(idx) {
                                worklist.push(idx);
                            }
                        }
                    }
                    InstKind::MemSet { size, .. } if *size > 8 => {
                        if let Some(&idx) = name_to_idx.get("_memset") {
                            if reachable.insert(idx) {
                                worklist.push(idx);
                            }
                        }
                    }
                    InstKind::InlineAsm(_) => {
                        // Conservative: inline assembly might reference any internal symbol.
                        return;
                    }
                    _ => {}
                }
            }
        }
    }

    let mut idx = 0usize;
    module.funcs.retain(|_| {
        let keep = reachable.contains(&idx);
        idx += 1;
        keep
    });
}

pub fn optimize(module: &mut IrModule, level: OptLevel) {
    match level {
        OptLevel::O0 => {
            for f in &mut module.funcs {
                cfg::prune_unreachable(f);
                crit_edge::split_critical_edges(f);
            }
        }
        OptLevel::O1 => {
            for f in &mut module.funcs {
                cfg::simplify_cfg(f);
                mem2reg::run_mem2reg(f);
                sccp::run_sccp(f);
                dce::run_dce(f);
                cfg::simplify_cfg(f);
                crit_edge::split_critical_edges(f);
            }
            prune_dead_internal_funcs(module);
        }
        OptLevel::O2 => {
            // Initial SSA promotion so inliner sees clean IR
            for f in &mut module.funcs {
                cfg::simplify_cfg(f);
                mem2reg::run_mem2reg(f);
            }

            // Function inlining + post-inline SSA promotion
            if inline::run_inline(module) {
                for f in &mut module.funcs {
                    cfg::simplify_cfg(f);
                    mem2reg::run_mem2reg(f);
                }
            }

            // Fixpoint optimization loop per function
            for f in &mut module.funcs {
                for _ in 0..4 {
                    let mut changed = false;
                    changed |= sccp::run_sccp(f);
                    changed |= gvn::run_gvn(f);
                    changed |= licm::run_licm(f);
                    changed |= dce::run_dce(f);
                    changed |= cfg::simplify_cfg(f);
                    if !changed {
                        break;
                    }
                }
                crit_edge::split_critical_edges(f);
            }
            prune_dead_internal_funcs(module);
        }
    }

    #[cfg(debug_assertions)]
    if let Err(errs) = verify_module(module) {
        panic!("IR verification failed after optimize({:?}):\n{}", level, errs.join("\n"));
    }
}
