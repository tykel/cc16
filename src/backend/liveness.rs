use crate::backend::mir::{MFunc, NUM_ALLOC_REGS};

/// Compact dense bitset for fast liveness dataflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitSet {
    words: Vec<u64>,
}

impl BitSet {
    pub fn new(num_bits: usize) -> Self {
        Self {
            words: vec![0; (num_bits + 63) / 64],
        }
    }

    pub fn insert(&mut self, bit: usize) -> bool {
        let w = bit / 64;
        let mask = 1u64 << (bit % 64);
        let old = self.words[w];
        self.words[w] |= mask;
        old != self.words[w]
    }

    pub fn remove(&mut self, bit: usize) {
        let w = bit / 64;
        let mask = 1u64 << (bit % 64);
        self.words[w] &= !mask;
    }

    pub fn contains(&self, bit: usize) -> bool {
        (self.words[bit / 64] & (1u64 << (bit % 64))) != 0
    }

    pub fn union_with(&mut self, other: &BitSet) -> bool {
        let mut changed = false;
        for (a, &b) in self.words.iter_mut().zip(&other.words) {
            let old = *a;
            *a |= b;
            if *a != old {
                changed = true;
            }
        }
        changed
    }

    pub fn clear(&mut self) {
        for w in &mut self.words {
            *w = 0;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(wi, &word)| {
            BitIter {
                word,
                base: wi * 64,
            }
        })
    }
}

struct BitIter {
    word: u64,
    base: usize,
}

impl Iterator for BitIter {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        if self.word == 0 {
            return None;
        }
        let tz = self.word.trailing_zeros() as usize;
        self.word &= self.word - 1;
        Some(self.base + tz)
    }
}

pub struct LivenessInfo {
    pub live_in: Vec<BitSet>,
    pub live_out: Vec<BitSet>,
}

pub fn compute_liveness(func: &MFunc) -> LivenessInfo {
    let n_nodes = NUM_ALLOC_REGS + func.num_vregs as usize;
    let n_blocks = func.blocks.len();

    let mut use_sets: Vec<BitSet> = Vec::with_capacity(n_blocks);
    let mut def_sets: Vec<BitSet> = Vec::with_capacity(n_blocks);
    let mut tmp_uses = Vec::new();
    let mut tmp_defs = Vec::new();

    for bb in &func.blocks {
        let mut u = BitSet::new(n_nodes);
        let mut d = BitSet::new(n_nodes);

        for inst in &bb.insts {
            tmp_uses.clear();
            tmp_defs.clear();
            inst.uses(&mut tmp_uses);
            inst.defs(&mut tmp_defs);
            for &r in &tmp_uses {
                if let Some(id) = r.node_id() {
                    if !d.contains(id) {
                        u.insert(id);
                    }
                }
            }
            for &r in &tmp_defs {
                if let Some(id) = r.node_id() {
                    d.insert(id);
                }
            }
        }

        tmp_uses.clear();
        tmp_defs.clear();
        bb.term.uses(&mut tmp_uses);
        bb.term.defs(&mut tmp_defs);
        for &r in &tmp_uses {
            if let Some(id) = r.node_id() {
                if !d.contains(id) {
                    u.insert(id);
                }
            }
        }
        for &r in &tmp_defs {
            if let Some(id) = r.node_id() {
                d.insert(id);
            }
        }

        use_sets.push(u);
        def_sets.push(d);
    }

    let succs: Vec<Vec<usize>> = func.blocks.iter().map(|b| b.term.successors()).collect();
    let mut live_in: Vec<BitSet> = (0..n_blocks).map(|_| BitSet::new(n_nodes)).collect();
    let mut live_out: Vec<BitSet> = (0..n_blocks).map(|_| BitSet::new(n_nodes)).collect();

    let mut changed = true;
    while changed {
        changed = false;
        for b in (0..n_blocks).rev() {
            let mut new_out = BitSet::new(n_nodes);
            for &s in &succs[b] {
                new_out.union_with(&live_in[s]);
            }
            let mut new_in = use_sets[b].clone();
            for bit in new_out.iter() {
                if !def_sets[b].contains(bit) {
                    new_in.insert(bit);
                }
            }
            if new_out != live_out[b] || new_in != live_in[b] {
                live_out[b] = new_out;
                live_in[b] = new_in;
                changed = true;
            }
        }
    }

    LivenessInfo { live_in, live_out }
}
