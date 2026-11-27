use crate::frontend::sema::Linkage;
use crate::ir::{AllocaId, ICmpPred, IrType};

pub const REG_RF: u8 = 15;
pub const NUM_ALLOC_REGS: usize = 15; // R0..=RE (0..=14)
pub const CALLER_SAVED: &[u8] = &[0, 1, 2, 3, 4, 5, 6, 7];
pub const CALLEE_SAVED: &[u8] = &[8, 9, 10, 11, 12, 13, 14];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Reg {
    Phys(u8),
    Virt(u32),
}

impl Reg {
    pub fn is_allocatable(self) -> bool {
        match self {
            Reg::Phys(r) => r < REG_RF,
            Reg::Virt(_) => true,
        }
    }

    pub fn node_id(self) -> Option<usize> {
        match self {
            Reg::Phys(r) if r < REG_RF => Some(r as usize),
            Reg::Phys(_) => None, // RF is fixed/reserved
            Reg::Virt(v) => Some(NUM_ALLOC_REGS + v as usize),
        }
    }

    pub fn name(self) -> String {
        match self {
            Reg::Phys(r) => format!("r{:x}", r),
            Reg::Virt(v) => format!("v{}", v),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SlotRef {
    Local(AllocaId),
    Spill(u32),
    Outgoing(u16),
    Incoming(u16),
    VaStart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadKind {
    Word,
    ByteU,
    ByteS,
}

impl LoadKind {
    pub fn from_ir_type(ty: IrType) -> Self {
        match ty {
            IrType::U8 => LoadKind::ByteU,
            IrType::I8 => LoadKind::ByteS,
            _ => LoadKind::Word,
        }
    }

    pub fn mnemonic(self) -> &'static str {
        match self {
            LoadKind::Word => "ldm",
            LoadKind::ByteU => "ldb",
            LoadKind::ByteS => "ldbs",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AluOp {
    Add,
    Sub,
    And,
    Or,
    Xor,
    Mul,
    Div,
    Rem,
    DivU,
    RemU,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftOp {
    Shl,
    Shr,
    Sar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CondCode {
    Z,
    Nz,
    C,
    Nc,
    A,
    Ae,
    B,
    Be,
    G,
    Ge,
    L,
    Le,
}

impl CondCode {
    pub fn from_icmp(pred: ICmpPred) -> Self {
        match pred {
            ICmpPred::Eq => CondCode::Z,
            ICmpPred::Ne => CondCode::Nz,
            ICmpPred::SLt => CondCode::L,
            ICmpPred::SLe => CondCode::Le,
            ICmpPred::SGt => CondCode::G,
            ICmpPred::SGe => CondCode::Ge,
            ICmpPred::ULt => CondCode::B,
            ICmpPred::ULe => CondCode::Be,
            ICmpPred::UGt => CondCode::A,
            ICmpPred::UGe => CondCode::Ae,
        }
    }

    pub fn invert(self) -> Self {
        match self {
            CondCode::Z => CondCode::Nz,
            CondCode::Nz => CondCode::Z,
            CondCode::C => CondCode::Nc,
            CondCode::Nc => CondCode::C,
            CondCode::A => CondCode::Be,
            CondCode::Ae => CondCode::B,
            CondCode::B => CondCode::Ae,
            CondCode::Be => CondCode::A,
            CondCode::G => CondCode::Le,
            CondCode::Ge => CondCode::L,
            CondCode::L => CondCode::Ge,
            CondCode::Le => CondCode::G,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CondCode::Z => "jz",
            CondCode::Nz => "jnz",
            CondCode::C => "jc",
            CondCode::Nc => "jnc",
            CondCode::A => "ja",
            CondCode::Ae => "jae",
            CondCode::B => "jb",
            CondCode::Be => "jbe",
            CondCode::G => "jg",
            CondCode::Ge => "jge",
            CondCode::L => "jl",
            CondCode::Le => "jle",
        }
    }

    pub fn set_str(self) -> &'static str {
        match self {
            CondCode::Z => "setz",
            CondCode::Nz => "setnz",
            CondCode::C => "setc",
            CondCode::Nc => "setnc",
            CondCode::A => "seta",
            CondCode::Ae => "setae",
            CondCode::B => "setb",
            CondCode::Be => "setbe",
            CondCode::G => "setg",
            CondCode::Ge => "setge",
            CondCode::L => "setl",
            CondCode::Le => "setle",
        }
    }

    pub fn cmov_str(self) -> &'static str {
        match self {
            CondCode::Z => "cmovz",
            CondCode::Nz => "cmovnz",
            CondCode::C => "cmovc",
            CondCode::Nc => "cmovnc",
            CondCode::A => "cmova",
            CondCode::Ae => "cmovae",
            CondCode::B => "cmovb",
            CondCode::Be => "cmovbe",
            CondCode::G => "cmovg",
            CondCode::Ge => "cmovge",
            CondCode::L => "cmovl",
            CondCode::Le => "cmovle",
        }
    }
}

#[derive(Debug, Clone)]
pub enum MCallTarget {
    Direct(String),
    Indirect(Reg),
}

#[derive(Debug, Clone)]
pub enum MInst {
    Ldi { dst: Reg, imm: u16 },
    LdiSym { dst: Reg, sym: String },
    Mov { dst: Reg, src: Reg },

    // Chip16 v2.0 Loads & Stores (word + native byte, base+disp, direct symbol, absolute addr, RF frame slot)
    LoadReg {
        dst: Reg,
        base: Reg,
        offset: u16,
        kind: LoadKind,
        volatile: bool,
    },
    LoadSym {
        dst: Reg,
        sym: String,
        kind: LoadKind,
        volatile: bool,
    },
    LoadAbs {
        dst: Reg,
        addr: u16,
        kind: LoadKind,
        volatile: bool,
    },
    LoadFrame {
        dst: Reg,
        slot: SlotRef,
        offset: u16,
        kind: LoadKind,
        volatile: bool,
    },
    StoreReg {
        val: Reg,
        base: Reg,
        offset: u16,
        is_byte: bool,
        volatile: bool,
    },
    StoreSym {
        val: Reg,
        sym: String,
        is_byte: bool,
        volatile: bool,
    },
    StoreAbs {
        val: Reg,
        addr: u16,
        is_byte: bool,
        volatile: bool,
    },
    StoreFrame {
        val: Reg,
        slot: SlotRef,
        offset: u16,
        is_byte: bool,
        volatile: bool,
    },

    Alu3 { op: AluOp, dst: Reg, lhs: Reg, rhs: Reg },
    /// 2-operand destructive immediate ALU (`dst = dst op imm`): `dst` is BOTH use and def!
    AluImm { op: AluOp, dst: Reg, imm: u16 },
    /// 2-operand destructive shift (`dst = dst op count`): `dst` is BOTH use and def!
    ShiftImm { op: ShiftOp, dst: Reg, count: u8 },
    ShiftReg { op: ShiftOp, dst: Reg, count: Reg },
    Not { dst: Reg, src: Reg },
    Neg { dst: Reg, src: Reg },
    /// Symbolic address relative to invariant `RF`; expanded in `frame.rs`.
    FrameAddr { dst: Reg, slot: SlotRef },
    /// Hardware SP push/pop & RF frame adjustment (inserted in `frame.rs`).
    Push(u8),
    Pop(u8),
    SubRf(u16),
    AddRf(u16),
    Call {
        target: MCallTarget,
        arg_regs: u8,
        has_ret: bool,
    },

    // Fused Flag Pseudos (atomic through IRC, expanded in frame.rs to cmp/drw/rect + set<cc>)
    CmpSet {
        pred: ICmpPred,
        dst: Reg,
        lhs: Reg,
        rhs: Reg,
    },
    CmpImmSet {
        pred: ICmpPred,
        dst: Reg,
        lhs: Reg,
        imm: u16,
    },
    DrwSet {
        dst: Reg,
        x: Reg,
        y: Reg,
        ptr: Reg,
    },
    RectSet {
        dst: Reg,
        x: Reg,
        y: Reg,
        color: Reg,
    },

    // Chip16 VM intrinsics (0x immediate + v2.0 Fx register forms)
    Nop,
    Cls,
    Vblnk,
    Bgc(u8),
    BgcReg(Reg),
    Spr(u16),
    SprReg { w: Reg, h: Reg },
    Drw { x: Reg, y: Reg, ptr: Reg },
    Rect { x: Reg, y: Reg, color: Reg },
    Flip(u8, u8),
    FlipReg(Reg),
    Rnd { dst: Reg, max: u16 },
    RndReg { dst: Reg, max: Reg },
    Pal(Reg),
    PalSym(String),
    Snd0,
    Snd0c,
    Snd1(u16),
    Snd2(u16),
    Snd3(u16),
    Snp { freq: Reg, ms: u16 },
    SnpReg { freq: Reg, ms: Reg },
    Sng { ad: u8, vtsr: u16 },
    SngReg { ad: Reg, vtsr: Reg },
    Snc(u8),
    SncReg(Reg),

    InlineAsm(String),

    // Post-expansion concrete instructions (emitted only in frame.rs / peephole.rs)
    Cmp { lhs: Reg, rhs: Reg },
    CmpImm { lhs: Reg, imm: u16 },
    SetCond { cond: CondCode, dst: Reg },
    Cmov { cond: CondCode, dst: Reg, src: Reg },
    JmpCond { cond: CondCode, label: String },
    JmpEq { lhs: Reg, rhs: Reg, label: String },
    JmpLabel(String),
    JmpReg(Reg),
    LocalLabel(String),
    Ret,
}

#[derive(Debug, Clone)]
pub enum MTerm {
    Br(usize),
    /// Fused compare + conditional branch (atomic through IRC!)
    CmpBr {
        pred: ICmpPred,
        lhs: Reg,
        rhs: Reg,
        true_bb: usize,
        false_bb: usize,
    },
    CmpImmBr {
        pred: ICmpPred,
        lhs: Reg,
        imm: u16,
        true_bb: usize,
        false_bb: usize,
    },
    DrwBr {
        x: Reg,
        y: Reg,
        ptr: Reg,
        hit_bb: usize,
        miss_bb: usize,
    },
    RectBr {
        x: Reg,
        y: Reg,
        color: Reg,
        hit_bb: usize,
        miss_bb: usize,
    },
    JumpTableBr {
        val: Reg,
        min_val: u16,
        table_label: String,
        default_bb: usize,
        targets: Vec<usize>,
        /// Two scratch virtual regs for bounds-check + table lookup
        tmp1: Reg,
        tmp2: Reg,
    },
    Ret { has_val: bool },
    Unreachable,
}

#[derive(Debug, Clone)]
pub struct MBlock {
    pub id: usize,
    pub label: String,
    pub insts: Vec<MInst>,
    pub term: MTerm,
}

#[derive(Debug, Clone)]
pub struct MJumpTable {
    pub label: String,
    pub target_labels: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct MFunc {
    pub name: String,
    pub linkage: Linkage,
    pub blocks: Vec<MBlock>,
    pub num_vregs: u32,
    /// Virtual registers inserted by IRC spill rewrite (marked unspillable!)
    pub unspillable: Vec<bool>,
    /// Alloca sizes & alignments for frame layout
    pub allocas: Vec<(AllocaId, u16, u16)>,
    pub num_spills: u32,
    pub max_outgoing_bytes: u16,
    pub incoming_fixed_stack_bytes: u16,
    pub used_callee_saved: Vec<u8>,
    pub jump_tables: Vec<MJumpTable>,
    pub loop_depths: Vec<u32>,
}

impl MFunc {
    pub fn new_vreg(&mut self) -> Reg {
        let id = self.num_vregs;
        self.num_vregs += 1;
        self.unspillable.push(false);
        Reg::Virt(id)
    }

    pub fn new_unspillable_vreg(&mut self) -> Reg {
        let id = self.num_vregs;
        self.num_vregs += 1;
        self.unspillable.push(true);
        Reg::Virt(id)
    }

    pub fn is_unspillable(&self, r: Reg) -> bool {
        match r {
            Reg::Phys(_) => true,
            Reg::Virt(v) => self.unspillable.get(v as usize).copied().unwrap_or(false),
        }
    }
}

impl MInst {
    pub fn is_move(&self) -> Option<(Reg, Reg)> {
        if let MInst::Mov { dst, src } = *self {
            if dst.is_allocatable() && src.is_allocatable() {
                return Some((dst, src));
            }
        }
        None
    }

    pub fn uses(&self, out: &mut Vec<Reg>) {
        match self {
            MInst::Ldi { .. }
            | MInst::LdiSym { .. }
            | MInst::LoadSym { .. }
            | MInst::LoadAbs { .. }
            | MInst::LoadFrame { .. }
            | MInst::FrameAddr { .. }
            | MInst::Push(_)
            | MInst::Pop(_)
            | MInst::SubRf(_)
            | MInst::AddRf(_)
            | MInst::Nop
            | MInst::Cls
            | MInst::Vblnk
            | MInst::Bgc(_)
            | MInst::Spr(_)
            | MInst::Flip(_, _)
            | MInst::Rnd { .. }
            | MInst::PalSym(_)
            | MInst::Snd0
            | MInst::Snd0c
            | MInst::Snd1(_)
            | MInst::Snd2(_)
            | MInst::Snd3(_)
            | MInst::Sng { .. }
            | MInst::Snc(_)
            | MInst::InlineAsm(_)
            | MInst::SetCond { .. }
            | MInst::JmpCond { .. }
            | MInst::JmpLabel(_)
            | MInst::LocalLabel(_)
            | MInst::Ret => {}
            MInst::Mov { src, .. }
            | MInst::LoadReg { base: src, .. }
            | MInst::StoreSym { val: src, .. }
            | MInst::StoreAbs { val: src, .. }
            | MInst::StoreFrame { val: src, .. }
            | MInst::Not { src, .. }
            | MInst::Neg { src, .. }
            | MInst::BgcReg(src)
            | MInst::FlipReg(src)
            | MInst::RndReg { max: src, .. }
            | MInst::SncReg(src)
            | MInst::Pal(src)
            | MInst::Snp { freq: src, .. }
            | MInst::CmpImm { lhs: src, .. }
            | MInst::JmpReg(src) => out.push(*src),
            MInst::AluImm { dst, .. } | MInst::ShiftImm { dst, .. } => out.push(*dst),
            MInst::ShiftReg { dst, count, .. } => {
                out.push(*dst);
                out.push(*count);
            }
            MInst::Cmov { dst, src, .. } => {
                out.push(*dst);
                out.push(*src);
            }
            MInst::StoreReg { val: a, base: b, .. }
            | MInst::Alu3 { lhs: a, rhs: b, .. }
            | MInst::SprReg { w: a, h: b }
            | MInst::SnpReg { freq: a, ms: b }
            | MInst::SngReg { ad: a, vtsr: b }
            | MInst::Cmp { lhs: a, rhs: b }
            | MInst::JmpEq { lhs: a, rhs: b, .. } => {
                out.push(*a);
                out.push(*b);
            }
            MInst::CmpSet { lhs, rhs, .. } => {
                out.push(*lhs);
                out.push(*rhs);
            }
            MInst::CmpImmSet { lhs, .. } => out.push(*lhs),
            MInst::Drw { x, y, ptr } | MInst::DrwSet { x, y, ptr, .. } => {
                out.push(*x);
                out.push(*y);
                out.push(*ptr);
            }
            MInst::Rect { x, y, color } | MInst::RectSet { x, y, color, .. } => {
                out.push(*x);
                out.push(*y);
                out.push(*color);
            }
            MInst::Call {
                target, arg_regs, ..
            } => {
                if let MCallTarget::Indirect(r) = target {
                    out.push(*r);
                }
                for r in 0..*arg_regs {
                    out.push(Reg::Phys(r));
                }
            }
        }
    }

    pub fn defs(&self, out: &mut Vec<Reg>) {
        match self {
            MInst::Ldi { dst, .. }
            | MInst::LdiSym { dst, .. }
            | MInst::Mov { dst, .. }
            | MInst::LoadReg { dst, .. }
            | MInst::LoadSym { dst, .. }
            | MInst::LoadAbs { dst, .. }
            | MInst::LoadFrame { dst, .. }
            | MInst::Alu3 { dst, .. }
            | MInst::AluImm { dst, .. }
            | MInst::ShiftImm { dst, .. }
            | MInst::ShiftReg { dst, .. }
            | MInst::Not { dst, .. }
            | MInst::Neg { dst, .. }
            | MInst::FrameAddr { dst, .. }
            | MInst::CmpSet { dst, .. }
            | MInst::CmpImmSet { dst, .. }
            | MInst::DrwSet { dst, .. }
            | MInst::RectSet { dst, .. }
            | MInst::Rnd { dst, .. }
            | MInst::RndReg { dst, .. }
            | MInst::SetCond { dst, .. }
            | MInst::Cmov { dst, .. } => out.push(*dst),
            MInst::Call { has_ret, .. } => {
                if *has_ret {
                    out.push(Reg::Phys(0));
                }
                for &r in CALLER_SAVED {
                    if !(*has_ret && r == 0) {
                        out.push(Reg::Phys(r));
                    }
                }
            }
            MInst::InlineAsm(_) => {
                for r in 0..REG_RF {
                    out.push(Reg::Phys(r));
                }
            }
            _ => {}
        }
    }

    pub fn remap_uses(&mut self, mut f: impl FnMut(Reg) -> Reg) {
        match self {
            MInst::Mov { src, .. }
            | MInst::LoadReg { base: src, .. }
            | MInst::StoreSym { val: src, .. }
            | MInst::StoreAbs { val: src, .. }
            | MInst::StoreFrame { val: src, .. }
            | MInst::Not { src, .. }
            | MInst::Neg { src, .. }
            | MInst::BgcReg(src)
            | MInst::FlipReg(src)
            | MInst::RndReg { max: src, .. }
            | MInst::SncReg(src)
            | MInst::Pal(src)
            | MInst::Snp { freq: src, .. }
            | MInst::CmpImm { lhs: src, .. }
            | MInst::JmpReg(src) => *src = f(*src),
            MInst::AluImm { dst, .. } | MInst::ShiftImm { dst, .. } => *dst = f(*dst),
            MInst::ShiftReg { dst, count, .. } => {
                *dst = f(*dst);
                *count = f(*count);
            }
            MInst::Cmov { dst, src, .. } => {
                *dst = f(*dst);
                *src = f(*src);
            }
            MInst::StoreReg { val: a, base: b, .. }
            | MInst::Alu3 { lhs: a, rhs: b, .. }
            | MInst::SprReg { w: a, h: b }
            | MInst::SnpReg { freq: a, ms: b }
            | MInst::SngReg { ad: a, vtsr: b }
            | MInst::Cmp { lhs: a, rhs: b }
            | MInst::JmpEq { lhs: a, rhs: b, .. } => {
                *a = f(*a);
                *b = f(*b);
            }
            MInst::CmpSet { lhs, rhs, .. } => {
                *lhs = f(*lhs);
                *rhs = f(*rhs);
            }
            MInst::CmpImmSet { lhs, .. } => *lhs = f(*lhs),
            MInst::Drw { x, y, ptr } | MInst::DrwSet { x, y, ptr, .. } => {
                *x = f(*x);
                *y = f(*y);
                *ptr = f(*ptr);
            }
            MInst::Rect { x, y, color } | MInst::RectSet { x, y, color, .. } => {
                *x = f(*x);
                *y = f(*y);
                *color = f(*color);
            }
            MInst::Call {
                target: MCallTarget::Indirect(r),
                ..
            } => *r = f(*r),
            _ => {}
        }
    }

    pub fn remap_defs(&mut self, mut f: impl FnMut(Reg) -> Reg) {
        match self {
            MInst::Ldi { dst, .. }
            | MInst::LdiSym { dst, .. }
            | MInst::Mov { dst, .. }
            | MInst::LoadReg { dst, .. }
            | MInst::LoadSym { dst, .. }
            | MInst::LoadAbs { dst, .. }
            | MInst::LoadFrame { dst, .. }
            | MInst::Alu3 { dst, .. }
            | MInst::AluImm { dst, .. }
            | MInst::ShiftImm { dst, .. }
            | MInst::ShiftReg { dst, .. }
            | MInst::Not { dst, .. }
            | MInst::Neg { dst, .. }
            | MInst::FrameAddr { dst, .. }
            | MInst::CmpSet { dst, .. }
            | MInst::CmpImmSet { dst, .. }
            | MInst::DrwSet { dst, .. }
            | MInst::RectSet { dst, .. }
            | MInst::Rnd { dst, .. }
            | MInst::RndReg { dst, .. }
            | MInst::SetCond { dst, .. }
            | MInst::Cmov { dst, .. } => *dst = f(*dst),
            _ => {}
        }
    }
}

impl MTerm {
    pub fn successors(&self) -> Vec<usize> {
        match self {
            MTerm::Br(b) => vec![*b],
            MTerm::CmpBr {
                true_bb, false_bb, ..
            }
            | MTerm::CmpImmBr {
                true_bb, false_bb, ..
            } => {
                if true_bb == false_bb {
                    vec![*true_bb]
                } else {
                    vec![*true_bb, *false_bb]
                }
            }
            MTerm::DrwBr {
                hit_bb, miss_bb, ..
            }
            | MTerm::RectBr {
                hit_bb, miss_bb, ..
            } => {
                if hit_bb == miss_bb {
                    vec![*hit_bb]
                } else {
                    vec![*hit_bb, *miss_bb]
                }
            }
            MTerm::JumpTableBr {
                default_bb,
                targets,
                ..
            } => {
                let mut v = vec![*default_bb];
                for &t in targets {
                    if !v.contains(&t) {
                        v.push(t);
                    }
                }
                v
            }
            MTerm::Ret { .. } | MTerm::Unreachable => Vec::new(),
        }
    }

    pub fn uses(&self, out: &mut Vec<Reg>) {
        match self {
            MTerm::CmpBr { lhs, rhs, .. } => {
                out.push(*lhs);
                out.push(*rhs);
            }
            MTerm::CmpImmBr { lhs, .. } => out.push(*lhs),
            MTerm::DrwBr { x, y, ptr, .. } => {
                out.push(*x);
                out.push(*y);
                out.push(*ptr);
            }
            MTerm::RectBr { x, y, color, .. } => {
                out.push(*x);
                out.push(*y);
                out.push(*color);
            }
            MTerm::JumpTableBr { val, .. } => out.push(*val),
            MTerm::Ret { has_val: true } => out.push(Reg::Phys(0)),
            _ => {}
        }
    }

    pub fn defs(&self, out: &mut Vec<Reg>) {
        if let MTerm::JumpTableBr { tmp1, tmp2, .. } = self {
            out.push(*tmp1);
            out.push(*tmp2);
        }
    }

    pub fn remap_regs(&mut self, mut f: impl FnMut(Reg) -> Reg) {
        match self {
            MTerm::CmpBr { lhs, rhs, .. } => {
                *lhs = f(*lhs);
                *rhs = f(*rhs);
            }
            MTerm::CmpImmBr { lhs, .. } => *lhs = f(*lhs),
            MTerm::DrwBr { x, y, ptr, .. } => {
                *x = f(*x);
                *y = f(*y);
                *ptr = f(*ptr);
            }
            MTerm::RectBr { x, y, color, .. } => {
                *x = f(*x);
                *y = f(*y);
                *color = f(*color);
            }
            MTerm::JumpTableBr {
                val, tmp1, tmp2, ..
            } => {
                *val = f(*val);
                *tmp1 = f(*tmp1);
                *tmp2 = f(*tmp2);
            }
            _ => {}
        }
    }
}
