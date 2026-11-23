use std::collections::{HashMap, HashSet};

use crate::backend::liveness::{compute_liveness, BitSet};
use crate::backend::mir::*;

const K: usize = NUM_ALLOC_REGS; // 15 allocatable physical registers: R0..=RE

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MoveState {
    Coalesced,
    Constrained,
    Frozen,
    Worklist,
    Active,
}

#[derive(Debug, Clone, Copy)]
struct MoveInfo {
    dst: usize,
    src: usize,
    state: MoveState,
}

/// George & Appel Iterated Register Coalescing (IRC) over `K = 15` registers (`R0`..`RE`).
/// Repeats Build -> Simplify/Coalesce/Freeze/Spill -> AssignColors -> RewriteProgram until 0 spills,
/// then verifies zero interference violations and records used callee-saved registers (`R8`..`RE`).
pub fn allocate_registers(func: &mut MFunc) {
    let mut round = 0usize;
    loop {
        round += 1;
        assert!(
            round <= 64,
            "IRC failed to converge after 64 rounds in {}",
            func.name
        );

        let n_nodes = K + func.num_vregs as usize;
        let remat = find_rematerializable(func);
        let mut irc = IrcState::new(n_nodes, func);
        irc.build(func);
        // Rematerializable values (Ldi / LdiSym / FrameAddr) cost 1-2 cycles and 0 stack bytes
        // to regenerate instead of ~6 cycles + stack slot for a memory spill, so spill them first.
        for &reg in remat.keys() {
            if let Some(nid) = reg.node_id() {
                if irc.spill_cost[nid].is_finite() {
                    irc.spill_cost[nid] *= 0.2;
                }
            }
        }
        irc.make_worklist();

        while !irc.simplify_worklist.is_empty()
            || !irc.worklist_moves.is_empty()
            || !irc.freeze_worklist.is_empty()
            || !irc.spill_worklist.is_empty()
        {
            if !irc.simplify_worklist.is_empty() {
                irc.simplify();
            } else if !irc.worklist_moves.is_empty() {
                irc.coalesce();
            } else if !irc.freeze_worklist.is_empty() {
                irc.freeze();
            } else if !irc.spill_worklist.is_empty() {
                irc.select_spill(func);
            }
        }

        irc.assign_colors();

        if irc.spilled_nodes.is_empty() {
            // Apply final colors to all virtual registers & remove self-moves
            apply_colors(func, &irc.color);
            verify_coloring(func);
            record_callee_saved(func);
            return;
        }

        // Rewrite spilled VRegs: rematerialize pure constants/addrs, stack-spill the rest
        rewrite_spills(func, &irc.spilled_nodes, &remat);
    }
}

#[derive(Debug, Clone)]
enum RematDef {
    Ldi(u16),
    LdiSym(String),
    FrameAddr(SlotRef),
}

impl RematDef {
    fn emit(&self, dst: Reg) -> MInst {
        match self {
            RematDef::Ldi(imm) => MInst::Ldi { dst, imm: *imm },
            RematDef::LdiSym(sym) => MInst::LdiSym {
                dst,
                sym: sym.clone(),
            },
            RematDef::FrameAddr(slot) => MInst::FrameAddr { dst, slot: *slot },
        }
    }
}

/// Finds virtual registers with a single pure, RF-invariant defining instruction
/// (`Ldi`, `LdiSym`, or `FrameAddr`) that can be rematerialized cheaply on spill.
fn find_rematerializable(func: &MFunc) -> HashMap<Reg, RematDef> {
    let mut def_counts: HashMap<Reg, usize> = HashMap::new();
    let mut candidates: HashMap<Reg, RematDef> = HashMap::new();
    let mut defs = Vec::new();

    for bb in &func.blocks {
        for inst in &bb.insts {
            defs.clear();
            inst.defs(&mut defs);
            for &d in &defs {
                if matches!(d, Reg::Virt(_)) {
                    *def_counts.entry(d).or_insert(0) += 1;
                }
            }
            match inst {
                MInst::Ldi { dst, imm } if matches!(dst, Reg::Virt(_)) => {
                    candidates.insert(*dst, RematDef::Ldi(*imm));
                }
                MInst::LdiSym { dst, sym } if matches!(dst, Reg::Virt(_)) => {
                    candidates.insert(*dst, RematDef::LdiSym(sym.clone()));
                }
                MInst::FrameAddr { dst, slot } if matches!(dst, Reg::Virt(_)) => {
                    candidates.insert(*dst, RematDef::FrameAddr(*slot));
                }
                _ => {}
            }
        }
        defs.clear();
        bb.term.defs(&mut defs);
        for &d in &defs {
            if matches!(d, Reg::Virt(_)) {
                *def_counts.entry(d).or_insert(0) += 1;
            }
        }
    }

    candidates.retain(|reg, _| {
        let single_def = def_counts.get(reg).copied().unwrap_or(0) == 1;
        let spillable = match *reg {
            Reg::Virt(v) => !func.unspillable.get(v as usize).copied().unwrap_or(false),
            Reg::Phys(_) => false,
        };
        single_def && spillable
    });
    candidates
}

struct IrcState {
    n_nodes: usize,
    adj_set: HashSet<(usize, usize)>,
    adj_list: Vec<Vec<usize>>,
    degree: Vec<usize>,
    move_list: Vec<Vec<usize>>,
    moves: Vec<MoveInfo>,
    alias: Vec<usize>,
    color: Vec<Option<u8>>,
    spill_cost: Vec<f64>,

    simplify_worklist: Vec<usize>,
    freeze_worklist: Vec<usize>,
    spill_worklist: Vec<usize>,
    spilled_nodes: Vec<usize>,
    coalesced_nodes: HashSet<usize>,
    select_stack: Vec<usize>,
    on_stack: Vec<bool>,
    worklist_moves: Vec<usize>,
}

impl IrcState {
    fn new(n_nodes: usize, func: &MFunc) -> Self {
        let mut color = vec![None; n_nodes];
        let mut degree = vec![0usize; n_nodes];
        for r in 0..K {
            color[r] = Some(r as u8);
            degree[r] = usize::MAX / 4;
        }
        let mut spill_cost = vec![0.0; n_nodes];
        for v in 0..func.num_vregs as usize {
            if func.unspillable.get(v).copied().unwrap_or(false) {
                spill_cost[K + v] = f64::INFINITY;
            }
        }
        Self {
            n_nodes,
            adj_set: HashSet::new(),
            adj_list: vec![Vec::new(); n_nodes],
            degree,
            move_list: vec![Vec::new(); n_nodes],
            moves: Vec::new(),
            alias: (0..n_nodes).collect(),
            color,
            spill_cost,
            simplify_worklist: Vec::new(),
            freeze_worklist: Vec::new(),
            spill_worklist: Vec::new(),
            spilled_nodes: Vec::new(),
            coalesced_nodes: HashSet::new(),
            select_stack: Vec::new(),
            on_stack: vec![false; n_nodes],
            worklist_moves: Vec::new(),
        }
    }

    fn is_precolored(u: usize) -> bool {
        u < K
    }

    fn add_edge(&mut self, u: usize, v: usize) {
        if u == v {
            return;
        }
        let key = if u < v { (u, v) } else { (v, u) };
        if self.adj_set.insert(key) {
            if !Self::is_precolored(u) {
                self.adj_list[u].push(v);
                self.degree[u] += 1;
            }
            if !Self::is_precolored(v) {
                self.adj_list[v].push(u);
                self.degree[v] += 1;
            }
        }
    }

    fn build(&mut self, func: &MFunc) {
        let liveness = compute_liveness(func);
        let mut uses = Vec::new();
        let mut defs = Vec::new();

        for (bidx, bb) in func.blocks.iter().enumerate() {
            let depth = func.loop_depths.get(bidx).copied().unwrap_or(0).min(5);
            let weight = 10f64.powi(depth as i32);

            let mut live: BitSet = liveness.live_out[bidx].clone();

            // Terminator liveness/interference
            uses.clear();
            defs.clear();
            bb.term.uses(&mut uses);
            bb.term.defs(&mut defs);
            for &d in &defs {
                if let Some(dn) = d.node_id() {
                    live.insert(dn);
                    for l in live.iter() {
                        self.add_edge(dn, l);
                    }
                    // Also interfere with terminator uses (e.g. JumpTableBr tmp1/tmp2 vs val!)
                    for &u in &uses {
                        if let Some(un) = u.node_id() {
                            self.add_edge(dn, un);
                        }
                    }
                }
            }
            for &d in &defs {
                if let Some(dn) = d.node_id() {
                    live.remove(dn);
                    self.spill_cost[dn] += weight;
                }
            }
            for &u in &uses {
                if let Some(un) = u.node_id() {
                    live.insert(un);
                    self.spill_cost[un] += weight;
                }
            }

            // Walk instructions backward
            for inst in bb.insts.iter().rev() {
                uses.clear();
                defs.clear();
                inst.uses(&mut uses);
                inst.defs(&mut defs);

                if let Some((mdst, msrc)) = inst.is_move() {
                    if let (Some(dn), Some(sn)) = (mdst.node_id(), msrc.node_id()) {
                        live.remove(sn);
                        let mid = self.moves.len();
                        self.moves.push(MoveInfo {
                            dst: dn,
                            src: sn,
                            state: MoveState::Worklist,
                        });
                        self.move_list[dn].push(mid);
                        if sn != dn {
                            self.move_list[sn].push(mid);
                        }
                        self.worklist_moves.push(mid);
                    }
                }

                for &d in &defs {
                    if let Some(dn) = d.node_id() {
                        live.insert(dn);
                        self.spill_cost[dn] += weight;
                    }
                }
                for &d in &defs {
                    if let Some(dn) = d.node_id() {
                        for l in live.iter() {
                            self.add_edge(dn, l);
                        }
                    }
                }
                // For 2-op destructive instructions / CmpSet / DrwSet where a def is written
                // while uses are still needed, defs must also interfere with live-after; note that
                // `uses` become live BEFORE the inst (so `dn` doesn't need to interfere with `uses`
                // unless `inst` writes `dst` before finishing reading `uses`).
                // Specifically: `CmpSet`/`CmpImmSet`/`DrwSet` read lhs/rhs/x/y/ptr and then write dst -> safe to share!
                // `Ldm dst, addr` reads addr before writing dst -> safe to share!
                for &d in &defs {
                    if let Some(dn) = d.node_id() {
                        live.remove(dn);
                    }
                }
                for &u in &uses {
                    if let Some(un) = u.node_id() {
                        live.insert(un);
                        self.spill_cost[un] += weight;
                    }
                }
            }
        }
    }

    fn make_worklist(&mut self) {
        for n in K..self.n_nodes {
            if self.degree[n] >= K {
                self.spill_worklist.push(n);
            } else if self.move_related(n) {
                self.freeze_worklist.push(n);
            } else {
                self.simplify_worklist.push(n);
            }
        }
    }

    fn adjacent(&self, n: usize) -> Vec<usize> {
        self.adj_list[n]
            .iter()
            .copied()
            .filter(|&m| !self.on_stack[m] && !self.coalesced_nodes.contains(&m))
            .collect()
    }

    fn node_moves(&self, n: usize) -> Vec<usize> {
        self.move_list[n]
            .iter()
            .copied()
            .filter(|&m| matches!(self.moves[m].state, MoveState::Active | MoveState::Worklist))
            .collect()
    }

    fn move_related(&self, n: usize) -> bool {
        !self.node_moves(n).is_empty()
    }

    fn simplify(&mut self) {
        let Some(n) = self.simplify_worklist.pop() else {
            return;
        };
        if self.on_stack[n] || self.coalesced_nodes.contains(&n) {
            return;
        }
        self.select_stack.push(n);
        self.on_stack[n] = true;
        for m in self.adjacent(n) {
            self.decrement_degree(m);
        }
    }

    fn decrement_degree(&mut self, m: usize) {
        if Self::is_precolored(m) {
            return;
        }
        let d = self.degree[m];
        self.degree[m] = d.saturating_sub(1);
        if d == K {
            let mut nodes = self.adjacent(m);
            nodes.push(m);
            self.enable_moves(&nodes);
            self.spill_worklist.retain(|&x| x != m);
            if self.move_related(m) {
                self.freeze_worklist.push(m);
            } else {
                self.simplify_worklist.push(m);
            }
        }
    }

    fn enable_moves(&mut self, nodes: &[usize]) {
        for &n in nodes {
            for m in self.node_moves(n) {
                if self.moves[m].state == MoveState::Active {
                    self.moves[m].state = MoveState::Worklist;
                    self.worklist_moves.push(m);
                }
            }
        }
    }

    fn get_alias(&self, mut n: usize) -> usize {
        while self.coalesced_nodes.contains(&n) {
            n = self.alias[n];
        }
        n
    }

    fn add_worklist(&mut self, u: usize) {
        if !Self::is_precolored(u) && !self.move_related(u) && self.degree[u] < K {
            self.freeze_worklist.retain(|&x| x != u);
            if !self.on_stack[u]
                && !self.coalesced_nodes.contains(&u)
                && !self.simplify_worklist.contains(&u)
            {
                self.simplify_worklist.push(u);
            }
        }
    }

    fn ok(&self, t: usize, r: usize) -> bool {
        self.degree[t] < K || Self::is_precolored(t) || self.has_edge(t, r)
    }

    fn has_edge(&self, u: usize, v: usize) -> bool {
        let key = if u < v { (u, v) } else { (v, u) };
        self.adj_set.contains(&key)
    }

    fn conservative(&self, nodes: &[usize]) -> bool {
        let mut k = 0;
        let mut seen = HashSet::new();
        for &n in nodes {
            if seen.insert(n) && self.degree[n] >= K {
                k += 1;
            }
        }
        k < K
    }

    fn coalesce(&mut self) {
        let Some(m) = self.worklist_moves.pop() else {
            return;
        };
        if self.moves[m].state != MoveState::Worklist {
            return;
        }
        let x = self.get_alias(self.moves[m].dst);
        let y = self.get_alias(self.moves[m].src);
        let (u, v) = if Self::is_precolored(y) {
            (y, x)
        } else {
            (x, y)
        };

        if u == v {
            self.moves[m].state = MoveState::Coalesced;
            self.add_worklist(u);
        } else if Self::is_precolored(v) || self.has_edge(u, v) {
            self.moves[m].state = MoveState::Constrained;
            self.add_worklist(u);
            self.add_worklist(v);
        } else {
            let can_coalesce = if Self::is_precolored(u) {
                self.adjacent(v).iter().all(|&t| self.ok(t, u))
            } else {
                let mut combined = self.adjacent(u);
                combined.extend(self.adjacent(v));
                self.conservative(&combined)
            };
            if can_coalesce {
                self.moves[m].state = MoveState::Coalesced;
                self.combine(u, v);
                self.add_worklist(u);
            } else {
                self.moves[m].state = MoveState::Active;
            }
        }
    }

    fn combine(&mut self, u: usize, v: usize) {
        self.freeze_worklist.retain(|&x| x != v);
        self.spill_worklist.retain(|&x| x != v);
        self.simplify_worklist.retain(|&x| x != v);
        self.coalesced_nodes.insert(v);
        self.alias[v] = u;
        let v_moves = self.move_list[v].clone();
        self.move_list[u].extend(v_moves);
        self.enable_moves(&[v]);
        for t in self.adjacent(v) {
            self.add_edge(t, u);
            self.decrement_degree(t);
        }
        if !Self::is_precolored(u) && self.degree[u] >= K {
            self.freeze_worklist.retain(|&x| x != u);
            if !self.spill_worklist.contains(&u) {
                self.spill_worklist.push(u);
            }
        }
    }

    fn freeze(&mut self) {
        let Some(u) = self.freeze_worklist.pop() else {
            return;
        };
        if self.on_stack[u] || self.coalesced_nodes.contains(&u) {
            return;
        }
        self.simplify_worklist.push(u);
        self.freeze_moves(u);
    }

    fn freeze_moves(&mut self, u: usize) {
        for m in self.node_moves(u) {
            let x = self.get_alias(self.moves[m].dst);
            let y = self.get_alias(self.moves[m].src);
            let v = if y == self.get_alias(u) { x } else { y };
            self.moves[m].state = MoveState::Frozen;
            if !Self::is_precolored(v) && !self.move_related(v) && self.degree[v] < K {
                self.freeze_worklist.retain(|&n| n != v);
                if !self.on_stack[v]
                    && !self.coalesced_nodes.contains(&v)
                    && !self.simplify_worklist.contains(&v)
                {
                    self.simplify_worklist.push(v);
                }
            }
        }
    }

    fn select_spill(&mut self, func: &MFunc) {
        // Pick lowest `spill_cost / degree` node, strictly avoiding unspillable spill temps
        let mut best_idx = None;
        let mut best_score = f64::INFINITY;
        for (idx, &n) in self.spill_worklist.iter().enumerate() {
            if self.on_stack[n] || self.coalesced_nodes.contains(&n) {
                continue;
            }
            let unspill = n >= K && func.unspillable.get(n - K).copied().unwrap_or(false);
            let score = if unspill {
                f64::INFINITY
            } else {
                self.spill_cost[n] / (self.degree[n].max(1) as f64)
            };
            if best_idx.is_none() || score < best_score {
                best_score = score;
                best_idx = Some(idx);
            }
        }
        let Some(idx) = best_idx else {
            self.spill_worklist.clear();
            return;
        };
        let m = self.spill_worklist.swap_remove(idx);
        self.simplify_worklist.push(m);
        self.freeze_moves(m);
    }

    fn assign_colors(&mut self) {
        // Prefer caller-saved R0..R7 first (avoids unnecessary callee-saved PUSH/POP!),
        // then callee-saved R8..RE.
        let pref_order: [u8; K] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];

        while let Some(n) = self.select_stack.pop() {
            let mut used = [false; K];
            for &w in &self.adj_list[n] {
                let aw = self.get_alias(w);
                if let Some(c) = self.color[aw] {
                    used[c as usize] = true;
                }
            }
            if let Some(&c) = pref_order.iter().find(|&&c| !used[c as usize]) {
                self.color[n] = Some(c);
            } else {
                self.spilled_nodes.push(n);
            }
        }

        let coalesced: Vec<usize> = self.coalesced_nodes.iter().copied().collect();
        for n in coalesced {
            let a = self.get_alias(n);
            self.color[n] = self.color[a];
        }
    }
}

fn rewrite_spills(func: &mut MFunc, spilled: &[usize], remat_all: &HashMap<Reg, RematDef>) {
    let mut spill_slot: HashMap<Reg, SlotRef> = HashMap::new();
    let mut remat_spilled: HashMap<Reg, RematDef> = HashMap::new();
    for &node in spilled {
        if node >= K {
            let vreg = Reg::Virt((node - K) as u32);
            if let Some(def) = remat_all.get(&vreg) {
                remat_spilled.insert(vreg, def.clone());
            } else {
                let sid = func.num_spills;
                func.num_spills += 1;
                spill_slot.insert(vreg, SlotRef::Spill(sid));
            }
        }
    }

    let mut uses = Vec::new();
    let mut defs = Vec::new();

    for bidx in 0..func.blocks.len() {
        let old_insts = std::mem::take(&mut func.blocks[bidx].insts);
        let mut new_insts = Vec::with_capacity(old_insts.len());

        for mut inst in old_insts {
            uses.clear();
            defs.clear();
            inst.uses(&mut uses);
            inst.defs(&mut defs);

            // Drop the original defining instruction of any spilled rematerializable vreg
            if defs.len() == 1 && uses.is_empty() && remat_spilled.contains_key(&defs[0]) {
                continue;
            }

            let mut remap: HashMap<Reg, Reg> = HashMap::new();
            let mut reloaded: HashSet<Reg> = HashSet::new();

            // Reload or rematerialize each spilled use into 1 unspillable temp `t`
            for &u in &uses {
                if let Some(rdef) = remat_spilled.get(&u) {
                    if reloaded.insert(u) {
                        let t = func.new_unspillable_vreg();
                        new_insts.push(rdef.emit(t));
                        remap.insert(u, t);
                    }
                } else if let Some(&slot) = spill_slot.get(&u) {
                    if reloaded.insert(u) {
                        let t = func.new_unspillable_vreg();
                        new_insts.push(MInst::FrameAddr { dst: t, slot });
                        new_insts.push(MInst::Ldm {
                            dst: t,
                            addr: t,
                            volatile: false,
                        });
                        remap.insert(u, t);
                    }
                }
            }

            let mut stores_after: Vec<(Reg, SlotRef)> = Vec::new();
            let mut stored: HashSet<Reg> = HashSet::new();
            for &d in &defs {
                if let Some(&slot) = spill_slot.get(&d) {
                    if stored.insert(d) {
                        let t = if let Some(&existing) = remap.get(&d) {
                            existing // 2-op use+def reuses the same unspillable temp!
                        } else {
                            let t = func.new_unspillable_vreg();
                            remap.insert(d, t);
                            t
                        };
                        stores_after.push((t, slot));
                    }
                }
            }

            if !remap.is_empty() {
                inst.remap_uses(|r| remap.get(&r).copied().unwrap_or(r));
                inst.remap_defs(|r| remap.get(&r).copied().unwrap_or(r));
            }
            new_insts.push(inst);

            for (t, slot) in stores_after {
                let addr_tmp = func.new_unspillable_vreg();
                new_insts.push(MInst::FrameAddr {
                    dst: addr_tmp,
                    slot,
                });
                new_insts.push(MInst::Stm {
                    val: t,
                    addr: addr_tmp,
                    volatile: false,
                });
            }
        }

        // Also reload / rematerialize any spilled registers used in the terminator!
        uses.clear();
        func.blocks[bidx].term.uses(&mut uses);
        let mut tremap: HashMap<Reg, Reg> = HashMap::new();
        for &u in &uses {
            if let Some(rdef) = remat_spilled.get(&u) {
                if !tremap.contains_key(&u) {
                    let t = func.new_unspillable_vreg();
                    new_insts.push(rdef.emit(t));
                    tremap.insert(u, t);
                }
            } else if let Some(&slot) = spill_slot.get(&u) {
                if !tremap.contains_key(&u) {
                    let t = func.new_unspillable_vreg();
                    new_insts.push(MInst::FrameAddr { dst: t, slot });
                    new_insts.push(MInst::Ldm {
                        dst: t,
                        addr: t,
                        volatile: false,
                    });
                    tremap.insert(u, t);
                }
            }
        }
        if !tremap.is_empty() {
            func.blocks[bidx]
                .term
                .remap_regs(|r| tremap.get(&r).copied().unwrap_or(r));
        }

        func.blocks[bidx].insts = new_insts;
    }
}

fn apply_colors(func: &mut MFunc, color: &[Option<u8>]) {
    let map_reg = |r: Reg| -> Reg {
        match r {
            Reg::Phys(_) => r,
            Reg::Virt(v) => Reg::Phys(color[K + v as usize].expect("uncolored VReg")),
        }
    };

    for bb in &mut func.blocks {
        for inst in &mut bb.insts {
            inst.remap_uses(map_reg);
            inst.remap_defs(map_reg);
        }
        bb.term.remap_regs(map_reg);
        // Drop coalesced self-moves `mov rx, rx`
        bb.insts.retain(|inst| !matches!(inst, MInst::Mov { dst, src } if dst == src));
    }
}

fn record_callee_saved(func: &mut MFunc) {
    let mut used = [false; 16];
    let mut defs = Vec::new();
    for bb in &func.blocks {
        for inst in &bb.insts {
            defs.clear();
            inst.defs(&mut defs);
            for &r in &defs {
                if let Reg::Phys(p) = r {
                    if CALLEE_SAVED.contains(&p) {
                        used[p as usize] = true;
                    }
                }
            }
        }
        defs.clear();
        bb.term.defs(&mut defs);
        for &r in &defs {
            if let Reg::Phys(p) = r {
                if CALLEE_SAVED.contains(&p) {
                    used[p as usize] = true;
                }
            }
        }
    }
    func.used_callee_saved = CALLEE_SAVED
        .iter()
        .copied()
        .filter(|&r| used[r as usize])
        .collect();
}

/// Post-allocation sanity verifier: ensures no virtual registers remain.
fn verify_coloring(func: &MFunc) {
    let mut regs = Vec::new();
    for bb in &func.blocks {
        for inst in &bb.insts {
            regs.clear();
            inst.uses(&mut regs);
            inst.defs(&mut regs);
            for r in &regs {
                assert!(
                    matches!(r, Reg::Phys(_)),
                    "unallocated VReg {:?} left in {}",
                    r,
                    func.name
                );
            }
        }
        regs.clear();
        bb.term.uses(&mut regs);
        bb.term.defs(&mut regs);
        for r in &regs {
            assert!(
                matches!(r, Reg::Phys(_)),
                "unallocated VReg {:?} left in terminator of {}",
                r,
                func.name
            );
        }
    }
}
