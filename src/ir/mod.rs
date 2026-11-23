pub mod display;
pub mod dom;
pub mod lower;
pub mod verify;

use crate::frontend::sema::{C16Intrinsic, GlobalInit, Linkage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ValueId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AllocaId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IrType {
    Void,
    I8,
    U8,
    I16,
    U16,
    Ptr,
}

impl IrType {
    pub fn size_bytes(self) -> u16 {
        match self {
            IrType::Void => 0,
            IrType::I8 | IrType::U8 => 1,
            IrType::I16 | IrType::U16 | IrType::Ptr => 2,
        }
    }

    pub fn is_8bit(self) -> bool {
        matches!(self, IrType::I8 | IrType::U8)
    }

    pub fn is_signed(self) -> bool {
        matches!(self, IrType::I8 | IrType::I16)
    }
}

#[derive(Debug, Clone)]
pub struct IrModule {
    pub globals: Vec<IrGlobal>,
    pub strings: Vec<(String, Vec<u8>)>,
    pub funcs: Vec<IrFunc>,
}

#[derive(Debug, Clone)]
pub struct IrGlobal {
    pub asm_name: String,
    pub linkage: Linkage,
    pub init: GlobalInit,
}

#[derive(Debug, Clone)]
pub struct IrParam {
    pub val: ValueId,
    pub ty: IrType,
    /// If Some(size), parameter is a >2-byte struct passed inline on caller's outgoing stack.
    pub byval_size: Option<u16>,
}

#[derive(Debug, Clone)]
pub struct AllocaInfo {
    pub id: AllocaId,
    pub size: u16,
    pub align: u16,
    /// Set for scalar allocas eligible for `mem2reg` promotion.
    pub scalar_ty: Option<IrType>,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct IrFunc {
    pub name: String,
    pub ret_ty: IrType,
    pub sret_size: Option<u16>,
    pub sret_param: Option<ValueId>,
    pub params: Vec<IrParam>,
    pub is_variadic: bool,
    pub linkage: Linkage,
    pub is_inline: bool,
    pub allocas: Vec<AllocaInfo>,
    pub blocks: Vec<BasicBlock>,
    pub value_types: Vec<IrType>,
}

impl IrFunc {
    pub fn new_value(&mut self, ty: IrType) -> ValueId {
        let id = ValueId(self.value_types.len() as u32);
        self.value_types.push(ty);
        id
    }

    pub fn val_ty(&self, v: ValueId) -> IrType {
        self.value_types[v.0 as usize]
    }

    pub fn new_block(&mut self) -> BlockId {
        let id = BlockId(self.blocks.len() as u32);
        self.blocks.push(BasicBlock {
            id,
            phis: Vec::new(),
            insts: Vec::new(),
            term: Terminator::Unreachable,
        });
        id
    }

    pub fn block(&self, id: BlockId) -> &BasicBlock {
        &self.blocks[id.0 as usize]
    }

    pub fn block_mut(&mut self, id: BlockId) -> &mut BasicBlock {
        &mut self.blocks[id.0 as usize]
    }

    pub fn add_alloca(&mut self, size: u16, align: u16, scalar_ty: Option<IrType>, name: String) -> AllocaId {
        let id = AllocaId(self.allocas.len() as u32);
        self.allocas.push(AllocaInfo {
            id,
            size: size.max(1),
            align: align.max(1),
            scalar_ty,
            name,
        });
        id
    }
}

#[derive(Debug, Clone)]
pub struct BasicBlock {
    pub id: BlockId,
    pub phis: Vec<PhiNode>,
    pub insts: Vec<IrInst>,
    pub term: Terminator,
}

#[derive(Debug, Clone)]
pub struct PhiNode {
    pub dst: ValueId,
    pub ty: IrType,
    pub incoming: Vec<(BlockId, ValueId)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IrBinOp {
    Add,
    Sub,
    Mul,
    SDiv,
    UDiv,
    SRem,
    URem,
    And,
    Or,
    Xor,
    Shl,
    LShr,
    AShr,
}

impl IrBinOp {
    pub fn is_commutative(self) -> bool {
        matches!(
            self,
            IrBinOp::Add | IrBinOp::Mul | IrBinOp::And | IrBinOp::Or | IrBinOp::Xor
        )
    }

    pub fn may_trap(self) -> bool {
        matches!(
            self,
            IrBinOp::SDiv | IrBinOp::UDiv | IrBinOp::SRem | IrBinOp::URem
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IrUnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ICmpPred {
    Eq,
    Ne,
    SLt,
    SLe,
    SGt,
    SGe,
    ULt,
    ULe,
    UGt,
    UGe,
}

impl ICmpPred {
    pub fn invert(self) -> Self {
        match self {
            ICmpPred::Eq => ICmpPred::Ne,
            ICmpPred::Ne => ICmpPred::Eq,
            ICmpPred::SLt => ICmpPred::SGe,
            ICmpPred::SLe => ICmpPred::SGt,
            ICmpPred::SGt => ICmpPred::SLe,
            ICmpPred::SGe => ICmpPred::SLt,
            ICmpPred::ULt => ICmpPred::UGe,
            ICmpPred::ULe => ICmpPred::UGt,
            ICmpPred::UGt => ICmpPred::ULe,
            ICmpPred::UGe => ICmpPred::ULt,
        }
    }

    pub fn swap(self) -> Self {
        match self {
            ICmpPred::Eq => ICmpPred::Eq,
            ICmpPred::Ne => ICmpPred::Ne,
            ICmpPred::SLt => ICmpPred::SGt,
            ICmpPred::SLe => ICmpPred::SGe,
            ICmpPred::SGt => ICmpPred::SLt,
            ICmpPred::SGe => ICmpPred::SLe,
            ICmpPred::ULt => ICmpPred::UGt,
            ICmpPred::ULe => ICmpPred::UGe,
            ICmpPred::UGt => ICmpPred::ULt,
            ICmpPred::UGe => ICmpPred::ULe,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallTarget {
    Direct(String),
    Indirect(ValueId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallArg {
    Scalar(ValueId),
    ByVal { ptr: ValueId, size: u16 },
}

#[derive(Debug, Clone)]
pub struct IrInst {
    pub dst: Option<ValueId>,
    pub ty: IrType,
    pub kind: InstKind,
}

#[derive(Debug, Clone)]
pub enum InstKind {
    Const(u16),
    Undef,
    GlobalAddr(String),
    StackAddr(AllocaId),
    Load {
        ptr: ValueId,
        ty: IrType,
        volatile: bool,
    },
    Store {
        ptr: ValueId,
        val: ValueId,
        ty: IrType,
        volatile: bool,
    },
    BinOp {
        op: IrBinOp,
        lhs: ValueId,
        rhs: ValueId,
    },
    UnaryOp {
        op: IrUnaryOp,
        val: ValueId,
    },
    ICmp {
        pred: ICmpPred,
        lhs: ValueId,
        rhs: ValueId,
    },
    ZExt {
        val: ValueId,
    },
    SExt {
        val: ValueId,
    },
    Trunc {
        val: ValueId,
    },
    BoolNorm {
        val: ValueId,
    },
    Call {
        callee: CallTarget,
        args: Vec<CallArg>,
        fixed_count: usize,
        variadic: bool,
        sret: Option<(ValueId, u16)>,
    },
    MemCpy {
        dst: ValueId,
        src: ValueId,
        size: u16,
    },
    MemSet {
        dst: ValueId,
        val: u8,
        size: u16,
    },
    VaStart,
    Intrinsic {
        kind: C16Intrinsic,
        args: Vec<ValueId>,
        imms: Vec<u16>,
    },
    InlineAsm(String),
}

#[derive(Debug, Clone)]
pub enum Terminator {
    Br(BlockId),
    CondBr {
        cond: ValueId,
        then_bb: BlockId,
        else_bb: BlockId,
    },
    Switch {
        val: ValueId,
        default_bb: BlockId,
        cases: Vec<(u16, BlockId)>,
    },
    Ret(Option<ValueId>),
    Unreachable,
}

impl IrInst {
    pub fn has_side_effects(&self) -> bool {
        match &self.kind {
            InstKind::Const(_)
            | InstKind::Undef
            | InstKind::GlobalAddr(_)
            | InstKind::StackAddr(_)
            | InstKind::UnaryOp { .. }
            | InstKind::ICmp { .. }
            | InstKind::ZExt { .. }
            | InstKind::SExt { .. }
            | InstKind::Trunc { .. }
            | InstKind::BoolNorm { .. }
            | InstKind::VaStart => false,
            InstKind::BinOp { op, .. } => op.may_trap(),
            InstKind::Load { volatile, .. } => *volatile,
            InstKind::Store { .. }
            | InstKind::Call { .. }
            | InstKind::MemCpy { .. }
            | InstKind::MemSet { .. }
            | InstKind::InlineAsm(_) => true,
            InstKind::Intrinsic { kind, .. } => !matches!(kind, C16Intrinsic::StackPtr),
        }
    }

    pub fn writes_memory(&self) -> bool {
        matches!(
            self.kind,
            InstKind::Store { .. }
                | InstKind::Call { .. }
                | InstKind::MemCpy { .. }
                | InstKind::MemSet { .. }
                | InstKind::InlineAsm(_)
        )
    }

    pub fn reads_memory(&self) -> bool {
        match &self.kind {
            InstKind::Load { .. }
            | InstKind::Call { .. }
            | InstKind::MemCpy { .. }
            | InstKind::InlineAsm(_) => true,
            InstKind::Intrinsic { kind, .. } => {
                matches!(kind, C16Intrinsic::Drw | C16Intrinsic::Pal)
            }
            _ => false,
        }
    }

    pub fn for_each_use(&self, mut f: impl FnMut(ValueId)) {
        match &self.kind {
            InstKind::Const(_)
            | InstKind::Undef
            | InstKind::GlobalAddr(_)
            | InstKind::StackAddr(_)
            | InstKind::VaStart
            | InstKind::InlineAsm(_) => {}
            InstKind::Load { ptr, .. } => f(*ptr),
            InstKind::Store { ptr, val, .. } => {
                f(*ptr);
                f(*val);
            }
            InstKind::BinOp { lhs, rhs, .. } | InstKind::ICmp { lhs, rhs, .. } => {
                f(*lhs);
                f(*rhs);
            }
            InstKind::UnaryOp { val, .. }
            | InstKind::ZExt { val }
            | InstKind::SExt { val }
            | InstKind::Trunc { val }
            | InstKind::BoolNorm { val } => f(*val),
            InstKind::Call {
                callee, args, sret, ..
            } => {
                if let CallTarget::Indirect(v) = callee {
                    f(*v);
                }
                if let Some((sp, _)) = sret {
                    f(*sp);
                }
                for a in args {
                    match a {
                        CallArg::Scalar(v) => f(*v),
                        CallArg::ByVal { ptr, .. } => f(*ptr),
                    }
                }
            }
            InstKind::MemCpy { dst, src, .. } => {
                f(*dst);
                f(*src);
            }
            InstKind::MemSet { dst, .. } => f(*dst),
            InstKind::Intrinsic { args, .. } => {
                for &a in args {
                    f(a);
                }
            }
        }
    }

    pub fn remap_uses(&mut self, mut f: impl FnMut(ValueId) -> ValueId) {
        match &mut self.kind {
            InstKind::Const(_)
            | InstKind::Undef
            | InstKind::GlobalAddr(_)
            | InstKind::StackAddr(_)
            | InstKind::VaStart
            | InstKind::InlineAsm(_) => {}
            InstKind::Load { ptr, .. } => *ptr = f(*ptr),
            InstKind::Store { ptr, val, .. } => {
                *ptr = f(*ptr);
                *val = f(*val);
            }
            InstKind::BinOp { lhs, rhs, .. } | InstKind::ICmp { lhs, rhs, .. } => {
                *lhs = f(*lhs);
                *rhs = f(*rhs);
            }
            InstKind::UnaryOp { val, .. }
            | InstKind::ZExt { val }
            | InstKind::SExt { val }
            | InstKind::Trunc { val }
            | InstKind::BoolNorm { val } => *val = f(*val),
            InstKind::Call {
                callee, args, sret, ..
            } => {
                if let CallTarget::Indirect(v) = callee {
                    *v = f(*v);
                }
                if let Some((sp, _)) = sret {
                    *sp = f(*sp);
                }
                for a in args {
                    match a {
                        CallArg::Scalar(v) => *v = f(*v),
                        CallArg::ByVal { ptr, .. } => *ptr = f(*ptr),
                    }
                }
            }
            InstKind::MemCpy { dst, src, .. } => {
                *dst = f(*dst);
                *src = f(*src);
            }
            InstKind::MemSet { dst, .. } => *dst = f(*dst),
            InstKind::Intrinsic { args, .. } => {
                for a in args {
                    *a = f(*a);
                }
            }
        }
    }
}

impl Terminator {
    pub fn successors(&self) -> Vec<BlockId> {
        match self {
            Terminator::Br(b) => vec![*b],
            Terminator::CondBr {
                then_bb, else_bb, ..
            } => {
                if then_bb == else_bb {
                    vec![*then_bb]
                } else {
                    vec![*then_bb, *else_bb]
                }
            }
            Terminator::Switch {
                default_bb, cases, ..
            } => {
                let mut v = vec![*default_bb];
                for &(_, b) in cases {
                    if !v.contains(&b) {
                        v.push(b);
                    }
                }
                v
            }
            Terminator::Ret(_) | Terminator::Unreachable => Vec::new(),
        }
    }

    pub fn for_each_use(&self, mut f: impl FnMut(ValueId)) {
        match self {
            Terminator::CondBr { cond, .. } => f(*cond),
            Terminator::Switch { val, .. } => f(*val),
            Terminator::Ret(Some(v)) => f(*v),
            _ => {}
        }
    }

    pub fn remap_uses(&mut self, mut f: impl FnMut(ValueId) -> ValueId) {
        match self {
            Terminator::CondBr { cond, .. } => *cond = f(*cond),
            Terminator::Switch { val, .. } => *val = f(*val),
            Terminator::Ret(Some(v)) => *v = f(*v),
            _ => {}
        }
    }

    pub fn replace_target(&mut self, old: BlockId, new: BlockId) {
        match self {
            Terminator::Br(b) => {
                if *b == old {
                    *b = new;
                }
            }
            Terminator::CondBr {
                then_bb, else_bb, ..
            } => {
                if *then_bb == old {
                    *then_bb = new;
                }
                if *else_bb == old {
                    *else_bb = new;
                }
            }
            Terminator::Switch {
                default_bb, cases, ..
            } => {
                if *default_bb == old {
                    *default_bb = new;
                }
                for (_, b) in cases {
                    if *b == old {
                        *b = new;
                    }
                }
            }
            Terminator::Ret(_) | Terminator::Unreachable => {}
        }
    }
}
