use std::collections::HashMap;

use crate::ir::dom::DomInfo;
use crate::ir::*;
use crate::opt::cfg::replace_values;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum GvnKey {
    Const(IrType, u16),
    GlobalAddr(String),
    StackAddr(AllocaId),
    BinOp(IrBinOp, IrType, ValueId, ValueId),
    UnaryOp(IrUnaryOp, IrType, ValueId),
    ICmp(IrType, ICmpPred, ValueId, ValueId),
    ZExt(IrType, ValueId),
    SExt(IrType, ValueId),
    Trunc(IrType, ValueId),
    BoolNorm(IrType, ValueId),
}

/// Dominator-tree scoped Global Value Numbering (GVN) with local type-matching
/// store-to-load & redundant-load forwarding.
pub fn run_gvn(func: &mut IrFunc) -> bool {
    let dom = DomInfo::compute(func);
    let mut scopes: Vec<HashMap<GvnKey, ValueId>> = Vec::new();
    let mut repl: HashMap<ValueId, ValueId> = HashMap::new();
    let mut changed = false;

    gvn_dfs(BlockId(0), func, &dom, &mut scopes, &mut repl, &mut changed);

    if !repl.is_empty() {
        replace_values(func, &repl);
    }
    changed
}

fn resolve(mut v: ValueId, repl: &HashMap<ValueId, ValueId>) -> ValueId {
    let limit = repl.len();
    let mut steps = 0;
    while let Some(&next) = repl.get(&v) {
        if next == v || steps >= limit {
            break;
        }
        v = next;
        steps += 1;
    }
    v
}

fn lookup_gvn(scopes: &[HashMap<GvnKey, ValueId>], key: &GvnKey) -> Option<ValueId> {
    for sc in scopes.iter().rev() {
        if let Some(&v) = sc.get(key) {
            return Some(v);
        }
    }
    None
}

fn gvn_dfs(
    bid: BlockId,
    func: &mut IrFunc,
    dom: &DomInfo,
    scopes: &mut Vec<HashMap<GvnKey, ValueId>>,
    repl: &mut HashMap<ValueId, ValueId>,
    changed: &mut bool,
) {
    scopes.push(HashMap::new());

    // Block-local memory forwarding map: (ptr, exact_ty) -> ValueId
    let mut mem_vals: HashMap<(ValueId, IrType), ValueId> = HashMap::new();
    let mut keep = Vec::with_capacity(func.block(bid).insts.len());
    let old_insts = std::mem::take(&mut func.block_mut(bid).insts);

    for mut inst in old_insts {
        inst.remap_uses(|v| resolve(v, repl));

        // Handle memory clobbers & type-safe store/load forwarding
        match &inst.kind {
            InstKind::Store {
                ptr,
                val,
                ty,
                volatile,
            } => {
                // Any store may alias arbitrary pointers -> clear map, then record exact store if non-volatile
                mem_vals.clear();
                if !volatile && func.val_ty(*val) == *ty {
                    mem_vals.insert((*ptr, *ty), *val);
                }
                keep.push(inst);
                continue;
            }
            InstKind::MemCpy { .. }
            | InstKind::MemSet { .. }
            | InstKind::Call { .. }
            | InstKind::InlineAsm(_) => {
                mem_vals.clear();
                keep.push(inst);
                continue;
            }
            InstKind::Load { ptr, ty, volatile } => {
                if !volatile {
                    if let Some(&prev) = mem_vals.get(&(*ptr, *ty)) {
                        if let Some(dst) = inst.dst {
                            repl.insert(dst, prev);
                            *changed = true;
                            continue;
                        }
                    }
                    if let Some(dst) = inst.dst {
                        mem_vals.insert((*ptr, *ty), dst);
                    }
                }
                keep.push(inst);
                continue;
            }
            _ => {}
        }

        if let Some(dst) = inst.dst {
            if let Some(key) = make_gvn_key(&inst) {
                if let Some(existing) = lookup_gvn(scopes, &key) {
                    repl.insert(dst, existing);
                    *changed = true;
                    continue;
                }
                scopes.last_mut().unwrap().insert(key, dst);
            }
        }
        keep.push(inst);
    }

    func.block_mut(bid).insts = keep;

    let children = dom.dom_children.get(&bid).cloned().unwrap_or_default();
    for ch in children {
        gvn_dfs(ch, func, dom, scopes, repl, changed);
    }

    scopes.pop();
}

fn make_gvn_key(inst: &IrInst) -> Option<GvnKey> {
    Some(match &inst.kind {
        InstKind::Const(c) => GvnKey::Const(inst.ty, *c),
        InstKind::GlobalAddr(s) => GvnKey::GlobalAddr(s.clone()),
        InstKind::StackAddr(a) => GvnKey::StackAddr(*a),
        InstKind::BinOp { op, lhs, rhs } => {
            let (a, b) = if op.is_commutative() && lhs > rhs {
                (*rhs, *lhs)
            } else {
                (*lhs, *rhs)
            };
            GvnKey::BinOp(*op, inst.ty, a, b)
        }
        InstKind::UnaryOp { op, val } => GvnKey::UnaryOp(*op, inst.ty, *val),
        InstKind::ICmp { pred, lhs, rhs } => {
            let (p, a, b) = if lhs > rhs {
                (pred.swap(), *rhs, *lhs)
            } else {
                (*pred, *lhs, *rhs)
            };
            GvnKey::ICmp(inst.ty, p, a, b)
        }
        InstKind::ZExt { val } => GvnKey::ZExt(inst.ty, *val),
        InstKind::SExt { val } => GvnKey::SExt(inst.ty, *val),
        InstKind::Trunc { val } => GvnKey::Trunc(inst.ty, *val),
        InstKind::BoolNorm { val } => GvnKey::BoolNorm(inst.ty, *val),
        _ => return None,
    })
}
