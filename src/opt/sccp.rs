use std::collections::{HashMap, HashSet, VecDeque};

use crate::ir::*;
use crate::opt::cfg::{prune_unreachable, replace_values};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lattice {
    Top,
    Const(u16),
    Bottom,
}

impl Lattice {
    fn meet(self, other: Lattice) -> Lattice {
        match (self, other) {
            (Lattice::Top, x) | (x, Lattice::Top) => x,
            (Lattice::Const(a), Lattice::Const(b)) if a == b => Lattice::Const(a),
            _ => Lattice::Bottom,
        }
    }
}

/// Wegman-Zadeck Sparse Conditional Constant Propagation + Algebraic & Power-of-2 Strength Reduction.
pub fn run_sccp(func: &mut IrFunc) -> bool {
    let mut changed = false;

    // 1. Run Wegman-Zadeck lattice propagation
    let mut lat: HashMap<ValueId, Lattice> = HashMap::new();
    if let Some(sp) = func.sret_param {
        lat.insert(sp, Lattice::Bottom);
    }
    for p in &func.params {
        lat.insert(p.val, Lattice::Bottom);
    }

    // Build SSA def->uses map: ValueId -> Vec<(BlockId, UseKind)>
    #[derive(Clone, Copy)]
    enum UseSite {
        Phi(BlockId, usize),
        Inst(BlockId, usize),
        Term(BlockId),
    }
    let mut uses: HashMap<ValueId, Vec<UseSite>> = HashMap::new();
    for bb in &func.blocks {
        for (pi, phi) in bb.phis.iter().enumerate() {
            for &(_, v) in &phi.incoming {
                uses.entry(v).or_default().push(UseSite::Phi(bb.id, pi));
            }
        }
        for (ii, inst) in bb.insts.iter().enumerate() {
            inst.for_each_use(|v| uses.entry(v).or_default().push(UseSite::Inst(bb.id, ii)));
        }
        bb.term
            .for_each_use(|v| uses.entry(v).or_default().push(UseSite::Term(bb.id)));
    }

    let mut exec_edges: HashSet<(BlockId, BlockId)> = HashSet::new();
    let mut exec_blocks: HashSet<BlockId> = HashSet::new();
    let mut cfg_work: VecDeque<(Option<BlockId>, BlockId)> = VecDeque::new();
    let mut ssa_work: VecDeque<ValueId> = VecDeque::new();

    cfg_work.push_back((None, BlockId(0)));

    while !cfg_work.is_empty() || !ssa_work.is_empty() {
        while let Some((from, to)) = cfg_work.pop_front() {
            if let Some(pred) = from {
                if !exec_edges.insert((pred, to)) {
                    continue;
                }
            }
            let first_visit = exec_blocks.insert(to);
            let bb = func.block(to);
            for phi in &bb.phis {
                let nv = eval_phi(phi, to, &exec_edges, &lat);
                if update_lat(&mut lat, phi.dst, nv) {
                    ssa_work.push_back(phi.dst);
                }
            }
            if first_visit {
                for inst in &bb.insts {
                    if let Some(dst) = inst.dst {
                        let nv = eval_inst(inst, &lat, func);
                        if update_lat(&mut lat, dst, nv) {
                            ssa_work.push_back(dst);
                        }
                    }
                }
                enqueue_term(to, &bb.term, &lat, &mut cfg_work);
            }
        }

        while let Some(v) = ssa_work.pop_front() {
            if let Some(sites) = uses.get(&v) {
                for &site in sites {
                    match site {
                        UseSite::Phi(bid, pi) => {
                            if exec_blocks.contains(&bid) {
                                let phi = &func.block(bid).phis[pi];
                                let nv = eval_phi(phi, bid, &exec_edges, &lat);
                                if update_lat(&mut lat, phi.dst, nv) {
                                    ssa_work.push_back(phi.dst);
                                }
                            }
                        }
                        UseSite::Inst(bid, ii) => {
                            if exec_blocks.contains(&bid) {
                                let inst = &func.block(bid).insts[ii];
                                if let Some(dst) = inst.dst {
                                    let nv = eval_inst(inst, &lat, func);
                                    if update_lat(&mut lat, dst, nv) {
                                        ssa_work.push_back(dst);
                                    }
                                }
                            }
                        }
                        UseSite::Term(bid) => {
                            if exec_blocks.contains(&bid) {
                                let term = &func.block(bid).term;
                                enqueue_term(bid, term, &lat, &mut cfg_work);
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. Apply SCCP results: fold constant instructions, constant phis, constant branches/switches
    let mut dropped_edges: Vec<(BlockId, BlockId)> = Vec::new();
    let mut folded_term = false;
    for bb in &mut func.blocks {
        if !exec_blocks.contains(&bb.id) {
            continue;
        }
        // Replace constant phis with Const insts at top of block
        let mut new_consts = Vec::new();
        bb.phis.retain(|phi| {
            if let Some(&Lattice::Const(c)) = lat.get(&phi.dst) {
                new_consts.push(IrInst {
                    dst: Some(phi.dst),
                    ty: phi.ty,
                    kind: InstKind::Const(c),
                });
                changed = true;
                false
            } else {
                true
            }
        });
        if !new_consts.is_empty() {
            new_consts.extend(std::mem::take(&mut bb.insts));
            bb.insts = new_consts;
        }

        for inst in &mut bb.insts {
            if let Some(dst) = inst.dst {
                if !matches!(inst.kind, InstKind::Const(_)) && !inst.has_side_effects() {
                    if let Some(&Lattice::Const(c)) = lat.get(&dst) {
                        inst.kind = InstKind::Const(c);
                        changed = true;
                    }
                }
            }
        }

        let new_target = match &bb.term {
            Terminator::CondBr {
                cond,
                then_bb,
                else_bb,
            } => match lat.get(cond) {
                Some(&Lattice::Const(c)) => Some(if c != 0 { *then_bb } else { *else_bb }),
                _ => None,
            },
            Terminator::Switch {
                val,
                default_bb,
                cases,
            } => match lat.get(val) {
                Some(&Lattice::Const(c)) => Some(
                    cases
                        .iter()
                        .find(|&&(k, _)| k == c)
                        .map(|&(_, b)| b)
                        .unwrap_or(*default_bb),
                ),
                _ => None,
            },
            _ => None,
        };
        if let Some(target) = new_target {
            let orig_succs = bb.term.successors();
            bb.term = Terminator::Br(target);
            for s in orig_succs {
                if s != target {
                    dropped_edges.push((bb.id, s));
                }
            }
            folded_term = true;
            changed = true;
        }
    }

    for (pred, succ) in dropped_edges {
        for phi in &mut func.block_mut(succ).phis {
            phi.incoming.retain(|&(p, _)| p != pred);
        }
    }
    if folded_term {
        prune_unreachable(func);
    }

    // 3. Algebraic & Chip16 power-of-2 strength reductions
    changed |= run_inst_combine(func);
    changed
}

fn get_lat(lat: &HashMap<ValueId, Lattice>, v: ValueId) -> Lattice {
    lat.get(&v).copied().unwrap_or(Lattice::Top)
}

fn update_lat(lat: &mut HashMap<ValueId, Lattice>, v: ValueId, nv: Lattice) -> bool {
    let old = get_lat(lat, v);
    let merged = old.meet(nv);
    if merged != old {
        lat.insert(v, merged);
        true
    } else {
        false
    }
}

fn eval_phi(
    phi: &PhiNode,
    bid: BlockId,
    exec_edges: &HashSet<(BlockId, BlockId)>,
    lat: &HashMap<ValueId, Lattice>,
) -> Lattice {
    let mut acc = Lattice::Top;
    for &(pred, v) in &phi.incoming {
        if exec_edges.contains(&(pred, bid)) {
            acc = acc.meet(get_lat(lat, v));
        }
    }
    acc
}

fn enqueue_term(
    bid: BlockId,
    term: &Terminator,
    lat: &HashMap<ValueId, Lattice>,
    cfg_work: &mut VecDeque<(Option<BlockId>, BlockId)>,
) {
    match term {
        Terminator::Br(t) => cfg_work.push_back((Some(bid), *t)),
        Terminator::CondBr {
            cond,
            then_bb,
            else_bb,
        } => match get_lat(lat, *cond) {
            Lattice::Top => {}
            Lattice::Const(c) => {
                cfg_work.push_back((Some(bid), if c != 0 { *then_bb } else { *else_bb }));
            }
            Lattice::Bottom => {
                cfg_work.push_back((Some(bid), *then_bb));
                cfg_work.push_back((Some(bid), *else_bb));
            }
        },
        Terminator::Switch {
            val,
            default_bb,
            cases,
        } => match get_lat(lat, *val) {
            Lattice::Top => {}
            Lattice::Const(c) => {
                let target = cases
                    .iter()
                    .find(|&&(k, _)| k == c)
                    .map(|&(_, b)| b)
                    .unwrap_or(*default_bb);
                cfg_work.push_back((Some(bid), target));
            }
            Lattice::Bottom => {
                cfg_work.push_back((Some(bid), *default_bb));
                for &(_, b) in cases {
                    cfg_work.push_back((Some(bid), b));
                }
            }
        },
        Terminator::Ret(_) | Terminator::Unreachable => {}
    }
}

fn eval_inst(inst: &IrInst, lat: &HashMap<ValueId, Lattice>, func: &IrFunc) -> Lattice {
    match &inst.kind {
        InstKind::Const(c) => Lattice::Const(*c),
        InstKind::Undef => Lattice::Bottom,
        InstKind::UnaryOp { op, val } => match get_lat(lat, *val) {
            Lattice::Top => Lattice::Top,
            Lattice::Bottom => Lattice::Bottom,
            Lattice::Const(v) => Lattice::Const(match op {
                IrUnaryOp::Neg => v.wrapping_neg(),
                IrUnaryOp::Not => !v,
            }),
        },
        InstKind::BinOp { op, lhs, rhs } => {
            let l = get_lat(lat, *lhs);
            let r = get_lat(lat, *rhs);
            match (l, r) {
                (Lattice::Const(a), Lattice::Const(b)) => match fold_binop(*op, a, b) {
                    Some(res) => Lattice::Const(res),
                    None => Lattice::Bottom,
                },
                // Zero absorption when one side is constant 0
                (Lattice::Const(0), Lattice::Bottom) | (Lattice::Bottom, Lattice::Const(0))
                    if matches!(op, IrBinOp::Mul | IrBinOp::And) =>
                {
                    Lattice::Const(0)
                }
                (Lattice::Bottom, _) | (_, Lattice::Bottom) => Lattice::Bottom,
                _ => Lattice::Top,
            }
        }
        InstKind::ICmp { pred, lhs, rhs } => match (get_lat(lat, *lhs), get_lat(lat, *rhs)) {
            (Lattice::Const(a), Lattice::Const(b)) => {
                Lattice::Const(if fold_icmp(*pred, a, b) { 1 } else { 0 })
            }
            (Lattice::Bottom, _) | (_, Lattice::Bottom) => Lattice::Bottom,
            _ => Lattice::Top,
        },
        InstKind::ZExt { val } => match get_lat(lat, *val) {
            Lattice::Const(v) => Lattice::Const(v & 0x00FF),
            other => other,
        },
        InstKind::SExt { val } => match get_lat(lat, *val) {
            Lattice::Const(v) => Lattice::Const(((v as u8) as i8) as i16 as u16),
            other => other,
        },
        InstKind::Trunc { val } => match get_lat(lat, *val) {
            Lattice::Const(v) => Lattice::Const(v & 0x00FF),
            other => other,
        },
        InstKind::BoolNorm { val } => match get_lat(lat, *val) {
            Lattice::Const(v) => {
                let masked = if func.val_ty(*val).is_8bit() {
                    v & 0x00FF
                } else {
                    v
                };
                Lattice::Const(if masked != 0 { 1 } else { 0 })
            }
            other => other,
        },
        _ => Lattice::Bottom,
    }
}

pub fn fold_binop(op: IrBinOp, a: u16, b: u16) -> Option<u16> {
    Some(match op {
        IrBinOp::Add => a.wrapping_add(b),
        IrBinOp::Sub => a.wrapping_sub(b),
        IrBinOp::Mul => a.wrapping_mul(b),
        IrBinOp::SDiv => {
            let sa = a as i16;
            let sb = b as i16;
            if sb == 0 || (sa == i16::MIN && sb == -1) {
                return None;
            }
            (sa / sb) as u16
        }
        IrBinOp::UDiv => {
            if b == 0 {
                return None;
            }
            a / b
        }
        IrBinOp::SRem => {
            let sa = a as i16;
            let sb = b as i16;
            if sb == 0 || (sa == i16::MIN && sb == -1) {
                return None;
            }
            (sa % sb) as u16
        }
        IrBinOp::URem => {
            if b == 0 {
                return None;
            }
            a % b
        }
        IrBinOp::And => a & b,
        IrBinOp::Or => a | b,
        IrBinOp::Xor => a ^ b,
        IrBinOp::Shl => a.wrapping_shl((b & 15) as u32),
        IrBinOp::LShr => a.wrapping_shr((b & 15) as u32),
        IrBinOp::AShr => ((a as i16).wrapping_shr((b & 15) as u32)) as u16,
    })
}

pub fn fold_icmp(pred: ICmpPred, a: u16, b: u16) -> bool {
    match pred {
        ICmpPred::Eq => a == b,
        ICmpPred::Ne => a != b,
        ICmpPred::SLt => (a as i16) < (b as i16),
        ICmpPred::SLe => (a as i16) <= (b as i16),
        ICmpPred::SGt => (a as i16) > (b as i16),
        ICmpPred::SGe => (a as i16) >= (b as i16),
        ICmpPred::ULt => a < b,
        ICmpPred::ULe => a <= b,
        ICmpPred::UGt => a > b,
        ICmpPred::UGe => a >= b,
    }
}

fn run_inst_combine(func: &mut IrFunc) -> bool {
    let mut consts: HashMap<ValueId, u16> = HashMap::new();
    let mut is_bool01: HashSet<ValueId> = HashSet::new();
    let mut zext_of: HashMap<ValueId, ValueId> = HashMap::new();
    let mut icmp_of: HashMap<ValueId, (ICmpPred, ValueId, ValueId)> = HashMap::new();
    for bb in &func.blocks {
        for inst in &bb.insts {
            if let Some(dst) = inst.dst {
                match &inst.kind {
                    InstKind::Const(c) => {
                        consts.insert(dst, *c);
                    }
                    InstKind::ICmp { pred, lhs, rhs } => {
                        is_bool01.insert(dst);
                        icmp_of.insert(dst, (*pred, *lhs, *rhs));
                    }
                    InstKind::BoolNorm { .. } => {
                        is_bool01.insert(dst);
                    }
                    InstKind::Intrinsic {
                        kind:
                            crate::frontend::sema::C16Intrinsic::Drw
                            | crate::frontend::sema::C16Intrinsic::Rect,
                        ..
                    } => {
                        is_bool01.insert(dst);
                    }
                    InstKind::ZExt { val } => {
                        zext_of.insert(dst, *val);
                    }
                    _ => {}
                }
            }
        }
    }

    let mut repl: HashMap<ValueId, ValueId> = HashMap::new();
    let mut changed = false;

    for bidx in 0..func.blocks.len() {
        let mut new_insts = Vec::with_capacity(func.blocks[bidx].insts.len());
        let old_insts = std::mem::take(&mut func.blocks[bidx].insts);

        for mut inst in old_insts {
            let Some(dst) = inst.dst else {
                new_insts.push(inst);
                continue;
            };

            match inst.kind {
                InstKind::BoolNorm { val } if is_bool01.contains(&val) => {
                    repl.insert(dst, val);
                    changed = true;
                    continue;
                }
                // Collapse `icmp Ne (zext? bool01), 0` -> `bool01` (enables direct CmpBr/DrwBr fusion!)
                InstKind::ICmp {
                    pred: ICmpPred::Ne,
                    lhs,
                    rhs,
                } if consts.get(&rhs) == Some(&0) => {
                    let unwrapped = zext_of.get(&lhs).copied().unwrap_or(lhs);
                    if is_bool01.contains(&unwrapped) {
                        repl.insert(dst, unwrapped);
                        changed = true;
                        continue;
                    }
                }
                // Collapse `icmp Eq (zext? (icmp P, a, b)), 0` -> `icmp P.invert(), a, b`
                InstKind::ICmp {
                    pred: ICmpPred::Eq,
                    lhs,
                    rhs,
                } if consts.get(&rhs) == Some(&0) => {
                    let unwrapped = zext_of.get(&lhs).copied().unwrap_or(lhs);
                    if let Some(&(p, a, b)) = icmp_of.get(&unwrapped) {
                        inst.kind = InstKind::ICmp {
                            pred: p.invert(),
                            lhs: a,
                            rhs: b,
                        };
                        icmp_of.insert(dst, (p.invert(), a, b));
                        changed = true;
                    }
                }
                InstKind::BinOp { op, lhs, rhs } => {
                    let lc = consts.get(&lhs).copied();
                    let rc = consts.get(&rhs).copied();

                    // Identity & absorption rules
                    let alias = match (op, lc, rc) {
                        (IrBinOp::Add | IrBinOp::Or | IrBinOp::Xor, _, Some(0)) => Some(lhs),
                        (IrBinOp::Add | IrBinOp::Or | IrBinOp::Xor, Some(0), _) => Some(rhs),
                        (IrBinOp::Sub | IrBinOp::Shl | IrBinOp::LShr | IrBinOp::AShr, _, Some(0)) => {
                            Some(lhs)
                        }
                        (IrBinOp::Mul | IrBinOp::SDiv | IrBinOp::UDiv, _, Some(1)) => Some(lhs),
                        (IrBinOp::Mul, Some(1), _) => Some(rhs),
                        (IrBinOp::And, _, Some(0xFFFF)) => Some(lhs),
                        (IrBinOp::And, Some(0xFFFF), _) => Some(rhs),
                        (IrBinOp::And | IrBinOp::Or, _, _) if lhs == rhs => Some(lhs),
                        _ => None,
                    };
                    if let Some(a) = alias {
                        repl.insert(dst, a);
                        changed = true;
                        continue;
                    }

                    // Zero results
                    if matches!(op, IrBinOp::Sub | IrBinOp::Xor) && lhs == rhs {
                        inst.kind = InstKind::Const(0);
                        consts.insert(dst, 0);
                        changed = true;
                        new_insts.push(inst);
                        continue;
                    }
                    if matches!(op, IrBinOp::Mul | IrBinOp::And)
                        && (lc == Some(0) || rc == Some(0))
                    {
                        inst.kind = InstKind::Const(0);
                        consts.insert(dst, 0);
                        changed = true;
                        new_insts.push(inst);
                        continue;
                    }

                    // Power-of-2 strength reductions:
                    // Mul by 2^k -> Shl k
                    if op == IrBinOp::Mul {
                        if let Some(c) = rc.filter(|&v| v > 1 && v.is_power_of_two()) {
                            let shift = c.trailing_zeros() as u16;
                            let sc = func.new_value(IrType::U16);
                            new_insts.push(IrInst {
                                dst: Some(sc),
                                ty: IrType::U16,
                                kind: InstKind::Const(shift),
                            });
                            consts.insert(sc, shift);
                            inst.kind = InstKind::BinOp {
                                op: IrBinOp::Shl,
                                lhs,
                                rhs: sc,
                            };
                            changed = true;
                        } else if let Some(c) = lc.filter(|&v| v > 1 && v.is_power_of_two()) {
                            let shift = c.trailing_zeros() as u16;
                            let sc = func.new_value(IrType::U16);
                            new_insts.push(IrInst {
                                dst: Some(sc),
                                ty: IrType::U16,
                                kind: InstKind::Const(shift),
                            });
                            consts.insert(sc, shift);
                            inst.kind = InstKind::BinOp {
                                op: IrBinOp::Shl,
                                lhs: rhs,
                                rhs: sc,
                            };
                            changed = true;
                        }
                    }

                    // UNSIGNED-ONLY UDiv by 2^k -> LShr k
                    if op == IrBinOp::UDiv {
                        if let Some(c) = rc.filter(|&v| v > 1 && v.is_power_of_two()) {
                            let shift = c.trailing_zeros() as u16;
                            let sc = func.new_value(IrType::U16);
                            new_insts.push(IrInst {
                                dst: Some(sc),
                                ty: IrType::U16,
                                kind: InstKind::Const(shift),
                            });
                            consts.insert(sc, shift);
                            inst.kind = InstKind::BinOp {
                                op: IrBinOp::LShr,
                                lhs,
                                rhs: sc,
                            };
                            changed = true;
                        }
                    }

                    // UNSIGNED-ONLY URem by 2^k -> And (2^k - 1)
                    if op == IrBinOp::URem {
                        if let Some(c) = rc.filter(|&v| v >= 1 && v.is_power_of_two()) {
                            let mask = c - 1;
                            let mc = func.new_value(IrType::U16);
                            new_insts.push(IrInst {
                                dst: Some(mc),
                                ty: IrType::U16,
                                kind: InstKind::Const(mask),
                            });
                            consts.insert(mc, mask);
                            inst.kind = InstKind::BinOp {
                                op: IrBinOp::And,
                                lhs,
                                rhs: mc,
                            };
                            changed = true;
                        }
                    }
                }
                _ => {}
            }
            new_insts.push(inst);
        }

        func.blocks[bidx].insts = new_insts;
    }

    if !repl.is_empty() {
        replace_values(func, &repl);
    }
    changed
}
