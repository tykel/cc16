use std::collections::{HashMap, HashSet};

use crate::ir::{BlockId, IrFunc};

#[derive(Debug, Clone)]
pub struct NaturalLoop {
    pub header: BlockId,
    pub latches: Vec<BlockId>,
    pub body: HashSet<BlockId>,
}

#[derive(Debug, Clone)]
pub struct DomInfo {
    pub rpo: Vec<BlockId>,
    pub rpo_index: HashMap<BlockId, usize>,
    pub preds: HashMap<BlockId, Vec<BlockId>>,
    pub succs: HashMap<BlockId, Vec<BlockId>>,
    pub idom: HashMap<BlockId, BlockId>,
    pub dom_children: HashMap<BlockId, Vec<BlockId>>,
    pub frontiers: HashMap<BlockId, Vec<BlockId>>,
}

impl DomInfo {
    pub fn compute(func: &IrFunc) -> Self {
        let mut succs: HashMap<BlockId, Vec<BlockId>> = HashMap::new();
        let mut preds: HashMap<BlockId, Vec<BlockId>> = HashMap::new();
        for bb in &func.blocks {
            let s = bb.term.successors();
            succs.insert(bb.id, s);
            preds.entry(bb.id).or_default();
        }

        // Compute RPO reachable from BlockId(0)
        let mut visited = HashSet::new();
        let mut postorder = Vec::new();
        if !func.blocks.is_empty() {
            dfs_postorder(BlockId(0), &succs, &mut visited, &mut postorder);
        }
        let mut rpo = postorder;
        rpo.reverse();

        let mut rpo_index = HashMap::new();
        for (i, &b) in rpo.iter().enumerate() {
            rpo_index.insert(b, i);
        }

        // Build predecessor lists restricted to reachable blocks
        for &b in &rpo {
            if let Some(ss) = succs.get(&b) {
                for &s in ss {
                    if rpo_index.contains_key(&s) {
                        preds.entry(s).or_default().push(b);
                    }
                }
            }
        }

        // Cooper-Harvey-Kennedy iterative dominator algorithm
        let mut idom: HashMap<BlockId, BlockId> = HashMap::new();
        if let Some(&entry) = rpo.first() {
            idom.insert(entry, entry);
        }

        let mut changed = true;
        while changed {
            changed = false;
            for &b in rpo.iter().skip(1) {
                let ps = &preds[&b];
                let mut new_idom = None;
                for &p in ps {
                    if idom.contains_key(&p) {
                        new_idom = Some(match new_idom {
                            None => p,
                            Some(cur) => intersect(p, cur, &idom, &rpo_index),
                        });
                    }
                }
                if let Some(nid) = new_idom {
                    if idom.get(&b).copied() != Some(nid) {
                        idom.insert(b, nid);
                        changed = true;
                    }
                }
            }
        }

        let mut dom_children: HashMap<BlockId, Vec<BlockId>> = HashMap::new();
        for &b in &rpo {
            dom_children.entry(b).or_default();
        }
        for &b in rpo.iter().skip(1) {
            if let Some(&d) = idom.get(&b) {
                if d != b {
                    dom_children.entry(d).or_default().push(b);
                }
            }
        }

        // Dominance frontiers
        let mut frontiers: HashMap<BlockId, Vec<BlockId>> = HashMap::new();
        for &b in &rpo {
            frontiers.entry(b).or_default();
        }
        for &b in &rpo {
            let ps = &preds[&b];
            if ps.len() >= 2 {
                let b_idom = idom.get(&b).copied();
                for &p in ps {
                    let mut runner = p;
                    while Some(runner) != b_idom {
                        let df = frontiers.entry(runner).or_default();
                        if !df.contains(&b) {
                            df.push(b);
                        }
                        match idom.get(&runner).copied() {
                            Some(next) if next != runner => runner = next,
                            _ => break,
                        }
                    }
                }
            }
        }

        Self {
            rpo,
            rpo_index,
            preds,
            succs,
            idom,
            dom_children,
            frontiers,
        }
    }

    pub fn dominates(&self, a: BlockId, b: BlockId) -> bool {
        if a == b {
            return true;
        }
        if !self.idom.contains_key(&b) {
            return false;
        }
        let mut cur = b;
        loop {
            if cur == a {
                return true;
            }
            match self.idom.get(&cur).copied() {
                Some(parent) if parent != cur => cur = parent,
                _ => return false,
            }
        }
    }

    pub fn find_natural_loops(&self) -> Vec<NaturalLoop> {
        let mut by_header: HashMap<BlockId, (Vec<BlockId>, HashSet<BlockId>)> = HashMap::new();
        for &b in &self.rpo {
            if let Some(ss) = self.succs.get(&b) {
                for &h in ss {
                    if self.dominates(h, b) {
                        let entry = by_header.entry(h).or_insert_with(|| {
                            let mut set = HashSet::new();
                            set.insert(h);
                            (Vec::new(), set)
                        });
                        if !entry.0.contains(&b) {
                            entry.0.push(b);
                        }
                        // Backward walk from latch `b` to header `h`
                        let mut stack = Vec::new();
                        if entry.1.insert(b) {
                            stack.push(b);
                        }
                        while let Some(cur) = stack.pop() {
                            if let Some(ps) = self.preds.get(&cur) {
                                for &p in ps {
                                    if entry.1.insert(p) {
                                        stack.push(p);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut loops: Vec<NaturalLoop> = by_header
            .into_iter()
            .map(|(header, (latches, body))| NaturalLoop {
                header,
                latches,
                body,
            })
            .collect();
        // Sort innermost-first (smaller body first, deterministic by header id)
        loops.sort_by_key(|l| (l.body.len(), l.header.0));
        loops
    }

    pub fn loop_depths(&self) -> HashMap<BlockId, u32> {
        let mut depths: HashMap<BlockId, u32> = HashMap::new();
        for lp in self.find_natural_loops() {
            for b in lp.body {
                *depths.entry(b).or_insert(0) += 1;
            }
        }
        depths
    }
}

fn dfs_postorder(
    b: BlockId,
    succs: &HashMap<BlockId, Vec<BlockId>>,
    visited: &mut HashSet<BlockId>,
    out: &mut Vec<BlockId>,
) {
    if !visited.insert(b) {
        return;
    }
    if let Some(ss) = succs.get(&b) {
        for &s in ss {
            dfs_postorder(s, succs, visited, out);
        }
    }
    out.push(b);
}

fn intersect(
    mut b1: BlockId,
    mut b2: BlockId,
    idom: &HashMap<BlockId, BlockId>,
    rpo_index: &HashMap<BlockId, usize>,
) -> BlockId {
    while b1 != b2 {
        while rpo_index[&b1] > rpo_index[&b2] {
            b1 = idom[&b1];
        }
        while rpo_index[&b2] > rpo_index[&b1] {
            b2 = idom[&b2];
        }
    }
    b1
}
