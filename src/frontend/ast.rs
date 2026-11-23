use crate::diag::Span;
use crate::frontend::token::{IntBase, IntSuffix};

#[derive(Debug, Clone)]
pub struct TranslationUnit {
    pub items: Vec<TopLevel>,
}

#[derive(Debug, Clone)]
pub enum TopLevel {
    FuncDef(FuncDef),
    Decl(DeclGroup),
}

#[derive(Debug, Clone)]
pub struct FuncDef {
    pub specs: DeclSpecs,
    pub decl: Declarator,
    pub body: Stmt,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct DeclGroup {
    pub specs: DeclSpecs,
    pub declarators: Vec<InitDeclarator>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct InitDeclarator {
    pub decl: Declarator,
    pub init: Option<Init>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageClass {
    Typedef,
    Extern,
    Static,
    Auto,
    Register,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TypeQuals {
    pub is_const: bool,
    pub is_volatile: bool,
    pub is_restrict: bool,
}

#[derive(Debug, Clone, Default)]
pub struct DeclSpecs {
    pub storage: Option<StorageClass>,
    pub is_inline: bool,
    pub quals: TypeQuals,
    pub specs: Vec<TypeSpec>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TypeSpec {
    Void,
    Bool,
    Char,
    Short,
    Int,
    Long,
    Float,
    Double,
    Signed,
    Unsigned,
    StructOrUnion(StructSpec),
    Enum(EnumSpec),
    TypedefName(String),
}

#[derive(Debug, Clone)]
pub struct StructSpec {
    pub is_union: bool,
    pub name: Option<String>,
    pub fields: Option<Vec<StructFieldDecl>>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct StructFieldDecl {
    pub specs: DeclSpecs,
    pub declarators: Vec<StructDeclarator>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct StructDeclarator {
    pub decl: Option<Declarator>,
    pub bitfield: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumSpec {
    pub name: Option<String>,
    pub variants: Option<Vec<EnumVariant>>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumVariant {
    pub name: String,
    pub value: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Declarator {
    pub name: Option<String>,
    /// Derived type constructors ordered from innermost (closest to ident) to outermost,
    /// wait: we store OUTERMOST-to-INNERMOST (so wrapping from inside out builds the exact C type).
    /// Specifically, applying `derived` in reverse order to the base type builds the full type:
    /// e.g. `int (*fp)(char)` -> `derived = [Pointer, Func([char])]` -> base `int`,
    /// wait: `fp` is pointer to function returning int!
    /// To make it crystal clear, `derived` is stored in **declaration application order**
    /// (innermost modifier applied LAST, i.e., `derived[0]` is what `name` directly IS!):
    /// - `int *p[4]` -> `derived = [Array(4), Pointer]` (`p` is array of 4 pointers to int).
    /// - `int (*fp)(char)` -> `derived = [Pointer, Func([char])]` (`fp` is pointer to func returning int).
    pub derived: Vec<DerivedDecl>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum DerivedDecl {
    Pointer(TypeQuals),
    Array(Option<Box<Expr>>, Span),
    Func {
        params: Vec<ParamDecl>,
        variadic: bool,
        /// `int f()` with empty parens (unspecified params in C89/C99)
        unspecified_params: bool,
        span: Span,
    },
}

#[derive(Debug, Clone)]
pub struct ParamDecl {
    pub specs: DeclSpecs,
    pub decl: Option<Declarator>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TypeName {
    pub specs: DeclSpecs,
    pub decl: Declarator,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Init {
    Expr(Expr),
    List(Vec<InitItem>, Span),
}

#[derive(Debug, Clone)]
pub struct InitItem {
    pub designators: Vec<Designator>,
    pub init: Init,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Designator {
    Field(String, Span),
    Index(Expr, Span),
}

#[derive(Debug, Clone)]
pub enum BlockItem {
    Decl(DeclGroup),
    Stmt(Stmt),
}

#[derive(Debug, Clone)]
pub enum ForInit {
    Decl(DeclGroup),
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    Block(Vec<BlockItem>),
    Expr(Option<Expr>),
    If {
        cond: Expr,
        then_branch: Box<Stmt>,
        else_branch: Option<Box<Stmt>>,
    },
    While {
        cond: Expr,
        body: Box<Stmt>,
    },
    DoWhile {
        body: Box<Stmt>,
        cond: Expr,
    },
    For {
        init: Option<ForInit>,
        cond: Option<Expr>,
        step: Option<Expr>,
        body: Box<Stmt>,
    },
    Switch {
        cond: Expr,
        body: Box<Stmt>,
    },
    Case {
        expr: Expr,
        body: Box<Stmt>,
    },
    Default {
        body: Box<Stmt>,
    },
    Label {
        name: String,
        body: Box<Stmt>,
    },
    Goto(String),
    Break,
    Continue,
    Return(Option<Expr>),
    InlineAsm(String),
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Plus,
    Neg,
    BitNot,
    LogNot,
    Deref,
    AddrOf,
    PreInc,
    PreDec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Shl,
    Shr,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    BitAnd,
    BitXor,
    BitOr,
    LogAnd,
    LogOr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    AddAssign,
    SubAssign,
    MulAssign,
    DivAssign,
    ModAssign,
    ShlAssign,
    ShrAssign,
    AndAssign,
    XorAssign,
    OrAssign,
}

#[derive(Debug, Clone)]
pub enum OffsetofStep {
    Field(String, Span),
    Index(Expr, Span),
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    IntLit {
        value: u64,
        suffix: IntSuffix,
        base: IntBase,
    },
    FloatLit(String),
    CharLit(i16),
    StringLit(Vec<u8>),
    Ident(String),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Assign {
        op: AssignOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Ternary {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    Comma {
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
    },
    Member {
        base: Box<Expr>,
        field: String,
    },
    PtrMember {
        base: Box<Expr>,
        field: String,
    },
    PostInc(Box<Expr>),
    PostDec(Box<Expr>),
    Cast {
        ty: TypeName,
        expr: Box<Expr>,
    },
    SizeofExpr(Box<Expr>),
    SizeofType(TypeName),
    CompoundLit {
        ty: TypeName,
        items: Vec<InitItem>,
    },
    BuiltinVaStart {
        ap: Box<Expr>,
        last_param: String,
    },
    BuiltinOffsetof {
        ty: TypeName,
        steps: Vec<OffsetofStep>,
    },
}
