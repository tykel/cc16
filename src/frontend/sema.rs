use std::collections::{HashMap, HashSet};

use crate::diag::{DiagBag, Span};
use crate::frontend::ast::*;
use crate::frontend::token::IntSuffix;
use crate::frontend::types::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SymId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Linkage {
    External,
    Internal,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum C16Intrinsic {
    Nop,
    Cls,
    Vblnk,
    Bgc,
    Spr,
    Drw,
    Rect,
    Flip,
    Rnd,
    Pal,
    Snd0,
    Snd0c,
    Snd1,
    Snd2,
    Snd3,
    Snp,
    Sng,
    Snc,
    StackPtr,
}

#[derive(Debug, Clone)]
pub enum SymKind {
    Var,
    Func,
    Param,
    Typedef,
    EnumConst(i32),
}

#[derive(Debug, Clone)]
pub struct Symbol {
    pub id: SymId,
    pub name: String,
    pub asm_name: String,
    pub ty: TypeId,
    pub linkage: Linkage,
    pub kind: SymKind,
    pub is_defined: bool,
    pub is_inline: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TypedUnit {
    pub types: TypeArena,
    pub symbols: Vec<Symbol>,
    pub globals: Vec<TypedGlobal>,
    pub funcs: Vec<TypedFunc>,
    pub strings: Vec<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub enum InitChunk {
    Bytes(Vec<u8>),
    Reloc { sym: String, addend: i16 },
}

#[derive(Debug, Clone)]
pub enum GlobalInit {
    Zero(u16),
    Data(Vec<InitChunk>),
}

#[derive(Debug, Clone)]
pub struct TypedGlobal {
    pub sym: SymId,
    pub asm_name: String,
    pub ty: TypeId,
    pub linkage: Linkage,
    pub init: GlobalInit,
}

#[derive(Debug, Clone)]
pub struct TypedLocal {
    pub sym: SymId,
    pub ty: TypeId,
}

#[derive(Debug, Clone)]
pub struct TypedFunc {
    pub sym: SymId,
    pub asm_name: String,
    pub ret_ty: TypeId,
    pub params: Vec<(SymId, TypeId)>,
    pub variadic: bool,
    pub linkage: Linkage,
    pub is_inline: bool,
    pub locals: Vec<TypedLocal>,
    pub body: TypedStmt,
}

#[derive(Debug, Clone)]
pub struct LocalFieldInit {
    pub byte_offset: u16,
    pub ty: TypeId,
    pub bitfield: Option<BitfieldLayout>,
    pub expr: TypedExpr,
}

#[derive(Debug, Clone)]
pub struct LocalInit {
    pub zero_first: bool,
    pub stores: Vec<LocalFieldInit>,
}

#[derive(Debug, Clone)]
pub struct TypedStmt {
    pub kind: TypedStmtKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TypedStmtKind {
    Block(Vec<TypedStmt>),
    DeclInit {
        sym: SymId,
        ty: TypeId,
        init: LocalInit,
    },
    Expr(Option<TypedExpr>),
    If {
        cond: TypedExpr,
        then_branch: Box<TypedStmt>,
        else_branch: Option<Box<TypedStmt>>,
    },
    While {
        cond: TypedExpr,
        body: Box<TypedStmt>,
    },
    DoWhile {
        body: Box<TypedStmt>,
        cond: TypedExpr,
    },
    For {
        init: Option<Box<TypedStmt>>,
        cond: Option<TypedExpr>,
        step: Option<TypedExpr>,
        body: Box<TypedStmt>,
    },
    Switch {
        cond: TypedExpr,
        promoted_ty: TypeId,
        body: Box<TypedStmt>,
        cases: Vec<u16>,
        has_default: bool,
    },
    Case {
        value: u16,
        body: Box<TypedStmt>,
    },
    Default {
        body: Box<TypedStmt>,
    },
    Label {
        name: String,
        body: Box<TypedStmt>,
    },
    Goto(String),
    Break,
    Continue,
    Return(Option<TypedExpr>),
    InlineAsm(String),
}

#[derive(Debug, Clone)]
pub struct TypedExpr {
    pub kind: TypedExprKind,
    pub ty: TypeId,
    pub is_lvalue: bool,
    pub is_volatile: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TypedExprKind {
    ConstInt(u16),
    StringLit(u32), // index into TypedUnit::strings
    Var(SymId),
    Cast {
        expr: Box<TypedExpr>,
    },
    Unary {
        op: UnaryOp,
        expr: Box<TypedExpr>,
    },
    Binary {
        op: BinaryOp,
        lhs: Box<TypedExpr>,
        rhs: Box<TypedExpr>,
    },
    /// Pointer +/- scaled integer offset, or ptr - ptr (elem_size stored)
    PtrArith {
        op: BinaryOp,
        lhs: Box<TypedExpr>,
        rhs: Box<TypedExpr>,
        elem_size: u16,
    },
    Assign {
        op: AssignOp,
        lhs: Box<TypedExpr>,
        rhs: Box<TypedExpr>,
        /// For compound assignments `lhs op= rhs`, common promoted type
        op_ty: TypeId,
        /// For pointer `p += n` / `p -= n`
        ptr_elem_size: u16,
    },
    Ternary {
        cond: Box<TypedExpr>,
        then_expr: Box<TypedExpr>,
        else_expr: Box<TypedExpr>,
    },
    Comma {
        lhs: Box<TypedExpr>,
        rhs: Box<TypedExpr>,
    },
    Call {
        callee: Box<TypedExpr>,
        args: Vec<TypedExpr>,
        fixed_count: usize,
        variadic: bool,
    },
    Member {
        base: Box<TypedExpr>,
        byte_offset: u16,
        bitfield: Option<BitfieldLayout>,
        is_deref: bool,
    },
    PostIncDec {
        is_inc: bool,
        expr: Box<TypedExpr>,
        step: u16,
    },
    PreIncDec {
        is_inc: bool,
        expr: Box<TypedExpr>,
        step: u16,
    },
    CompoundLit {
        sym: SymId,
        init: LocalInit,
    },
    VaStart {
        ap: Box<TypedExpr>,
    },
    Intrinsic {
        kind: C16Intrinsic,
        args: Vec<TypedExpr>,
        imms: Vec<u16>,
    },
}

#[derive(Debug, Clone, Copy)]
enum TagEntry {
    Struct(StructId),
    Union(StructId),
    Enum(EnumId),
}

#[derive(Default)]
struct Scope {
    syms: HashMap<String, SymId>,
    tags: HashMap<String, TagEntry>,
}

struct SwitchCtx {
    promoted_ty: TypeId,
    cases: HashSet<u16>,
    case_order: Vec<u16>,
    has_default: bool,
}

pub fn check(tu: &TranslationUnit, diags: &mut DiagBag) -> TypedUnit {
    let mut checker = Sema {
        types: TypeArena::new(),
        symbols: Vec::new(),
        globals: Vec::new(),
        global_index: HashMap::new(),
        funcs: Vec::new(),
        strings: Vec::new(),
        scopes: vec![Scope::default()],
        diags,
        next_local_static_id: 0,
        cur_func_ret: None,
        cur_func_name: None,
        cur_func_locals: Vec::new(),
        loop_depth: 0,
        switch_stack: Vec::new(),
        defined_labels: HashSet::new(),
        used_labels: Vec::new(),
        in_unevaluated: false,
    };

    for item in &tu.items {
        match item {
            TopLevel::Decl(dg) => checker.check_top_decl(dg),
            TopLevel::FuncDef(fd) => checker.check_func_def(fd),
        }
    }

    TypedUnit {
        types: checker.types,
        symbols: checker.symbols,
        globals: checker.globals,
        funcs: checker.funcs,
        strings: checker.strings,
    }
}

struct Sema<'a> {
    types: TypeArena,
    symbols: Vec<Symbol>,
    globals: Vec<TypedGlobal>,
    global_index: HashMap<SymId, usize>,
    funcs: Vec<TypedFunc>,
    strings: Vec<Vec<u8>>,
    scopes: Vec<Scope>,
    diags: &'a mut DiagBag,
    next_local_static_id: u32,

    cur_func_ret: Option<TypeId>,
    cur_func_name: Option<String>,
    cur_func_locals: Vec<TypedLocal>,
    loop_depth: usize,
    switch_stack: Vec<SwitchCtx>,
    defined_labels: HashSet<String>,
    used_labels: Vec<(String, Span)>,
    in_unevaluated: bool,
}

impl<'a> Sema<'a> {
    fn push_scope(&mut self) {
        self.scopes.push(Scope::default());
    }

    fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    fn is_file_scope(&self) -> bool {
        self.scopes.len() == 1
    }

    fn lookup_sym(&self, name: &str) -> Option<SymId> {
        for s in self.scopes.iter().rev() {
            if let Some(&id) = s.syms.get(name) {
                return Some(id);
            }
        }
        None
    }

    fn lookup_sym_current(&self, name: &str) -> Option<SymId> {
        self.scopes.last().and_then(|s| s.syms.get(name).copied())
    }

    fn lookup_tag(&self, name: &str) -> Option<TagEntry> {
        for s in self.scopes.iter().rev() {
            if let Some(&e) = s.tags.get(name) {
                return Some(e);
            }
        }
        None
    }

    fn lookup_tag_current(&self, name: &str) -> Option<TagEntry> {
        self.scopes.last().and_then(|s| s.tags.get(name).copied())
    }

    fn alloc_sym(
        &mut self,
        name: String,
        asm_name: String,
        ty: TypeId,
        linkage: Linkage,
        kind: SymKind,
        is_defined: bool,
        is_inline: bool,
        span: Span,
    ) -> SymId {
        let id = SymId(self.symbols.len() as u32);
        self.symbols.push(Symbol {
            id,
            name: name.clone(),
            asm_name,
            ty,
            linkage,
            kind,
            is_defined,
            is_inline,
            span,
        });
        if !name.is_empty() {
            self.scopes.last_mut().unwrap().syms.insert(name, id);
        }
        id
    }

    fn mangle_global(&self, name: &str, linkage: Linkage) -> String {
        match linkage {
            Linkage::External => format!("_{}", name),
            Linkage::Internal => format!(".S_{}", name),
            Linkage::Local => name.to_string(),
        }
    }

    fn mangle_block_static(&mut self, name: &str) -> String {
        let id = self.next_local_static_id;
        self.next_local_static_id += 1;
        format!(".S{}_{}", id, name)
    }

    fn intern_string(&mut self, mut bytes: Vec<u8>) -> u32 {
        bytes.push(0); // NUL terminator
        let id = self.strings.len() as u32;
        self.strings.push(bytes);
        id
    }

    fn string_label(id: u32) -> String {
        format!(".Lstr_{}", id)
    }

    // ---- Type resolution ----

    fn resolve_decl_specs(&mut self, ds: &DeclSpecs) -> TypeId {
        let mut saw_void = false;
        let mut saw_bool = false;
        let mut saw_char = false;
        let mut saw_short = false;
        let mut saw_int = false;
        let mut saw_long = 0usize;
        let mut saw_float = false;
        let mut saw_double = false;
        let mut saw_signed = false;
        let mut saw_unsigned = false;
        let mut custom: Option<TypeId> = None;

        for spec in &ds.specs {
            match spec {
                TypeSpec::Void => saw_void = true,
                TypeSpec::Bool => saw_bool = true,
                TypeSpec::Char => saw_char = true,
                TypeSpec::Short => saw_short = true,
                TypeSpec::Int => saw_int = true,
                TypeSpec::Long => saw_long += 1,
                TypeSpec::Float => saw_float = true,
                TypeSpec::Double => saw_double = true,
                TypeSpec::Signed => saw_signed = true,
                TypeSpec::Unsigned => saw_unsigned = true,
                TypeSpec::StructOrUnion(ss) => {
                    custom = Some(self.resolve_struct_spec(ss));
                }
                TypeSpec::Enum(es) => {
                    custom = Some(self.resolve_enum_spec(es));
                }
                TypeSpec::TypedefName(name) => {
                    if let Some(sid) = self.lookup_sym(name) {
                        if matches!(self.symbols[sid.0 as usize].kind, SymKind::Typedef) {
                            custom = Some(self.symbols[sid.0 as usize].ty);
                        } else {
                            self.diags.error(ds.span, format!("'{}' is not a typedef", name));
                            custom = Some(self.types.ty_i16);
                        }
                    } else {
                        self.diags.error(ds.span, format!("unknown type name '{}'", name));
                        custom = Some(self.types.ty_i16);
                    }
                }
            }
        }

        if saw_long > 0 {
            self.diags.error(
                ds.span,
                if saw_long >= 2 {
                    "'long long' is not supported in v1 (16-bit target)"
                } else {
                    "'long' (32-bit integer) is not supported in v1"
                },
            );
            return self.types.ty_i16;
        }
        if saw_float || saw_double {
            self.diags.error(
                ds.span,
                "floating-point types ('float'/'double') are not supported in v1",
            );
            return self.types.ty_i16;
        }
        if saw_signed && saw_unsigned {
            self.diags
                .error(ds.span, "both 'signed' and 'unsigned' in declaration specifiers");
        }

        let base = if let Some(ty) = custom {
            ty
        } else if saw_void {
            self.types.ty_void
        } else if saw_bool {
            self.types.ty_bool
        } else if saw_char {
            if saw_unsigned {
                self.types.ty_u8
            } else {
                self.types.ty_i8
            }
        } else if saw_short || saw_int || saw_signed || saw_unsigned {
            if saw_unsigned {
                self.types.ty_u16
            } else {
                self.types.ty_i16
            }
        } else {
            self.types.ty_i16
        };

        self.types.with_quals(base, ds.quals)
    }

    fn resolve_struct_spec(&mut self, ss: &StructSpec) -> TypeId {
        let sid = if let Some(name) = &ss.name {
            if ss.fields.is_some() {
                // Defining in current scope (or completing forward decl in current scope)
                if let Some(existing) = self.lookup_tag_current(name) {
                    match existing {
                        TagEntry::Struct(id) if !ss.is_union => id,
                        TagEntry::Union(id) if ss.is_union => id,
                        _ => {
                            self.diags
                                .error(ss.span, format!("tag '{}' redeclared with different kind", name));
                            self.types.new_struct(Some(name.clone()), ss.is_union)
                        }
                    }
                } else {
                    let id = self.types.new_struct(Some(name.clone()), ss.is_union);
                    let entry = if ss.is_union {
                        TagEntry::Union(id)
                    } else {
                        TagEntry::Struct(id)
                    };
                    self.scopes.last_mut().unwrap().tags.insert(name.clone(), entry);
                    id
                }
            } else if let Some(existing) = self.lookup_tag(name) {
                match existing {
                    TagEntry::Struct(id) if !ss.is_union => id,
                    TagEntry::Union(id) if ss.is_union => id,
                    _ => {
                        self.diags
                            .error(ss.span, format!("tag '{}' used with wrong struct/union kind", name));
                        self.types.new_struct(Some(name.clone()), ss.is_union)
                    }
                }
            } else {
                let id = self.types.new_struct(Some(name.clone()), ss.is_union);
                let entry = if ss.is_union {
                    TagEntry::Union(id)
                } else {
                    TagEntry::Struct(id)
                };
                self.scopes.last_mut().unwrap().tags.insert(name.clone(), entry);
                id
            }
        } else {
            self.types.new_struct(None, ss.is_union)
        };

        if let Some(fields) = &ss.fields {
            if self.types.struct_def(sid).complete {
                self.diags.error(ss.span, "redefinition of struct/union");
            } else {
                let mut raw = Vec::new();
                for fd in fields {
                    let base_ty = self.resolve_decl_specs(&fd.specs);
                    if fd.declarators.is_empty() {
                        // Anonymous struct/union member
                        if self.types.is_aggregate(base_ty) {
                            raw.push((None, base_ty, None));
                        }
                        continue;
                    }
                    for sd in &fd.declarators {
                        let (fname, fty) = if let Some(decl) = &sd.decl {
                            let ty = self.apply_declarator(base_ty, decl);
                            (decl.name.clone(), ty)
                        } else {
                            (None, base_ty)
                        };
                        let bf_width = if let Some(bf_expr) = &sd.bitfield {
                            if !self.types.is_integer(fty) {
                                self.diags
                                    .error(sd.span, "bitfield must have integer type");
                            }
                            let max_bits = self.types.size_of(fty) * 8;
                            let w = self.eval_ice(bf_expr).unwrap_or(0);
                            if w < 0 || w > max_bits as i32 {
                                self.diags.error(
                                    sd.span,
                                    format!("bitfield width {} out of range (0..={})", w, max_bits),
                                );
                                Some(1)
                            } else {
                                Some(w as u8)
                            }
                        } else {
                            if !self.types.is_complete(fty) {
                                self.diags
                                    .error(sd.span, "struct/union field has incomplete type");
                            }
                            None
                        };
                        raw.push((fname, fty, bf_width));
                    }
                }
                self.types.complete_struct(sid, raw);
            }
        }

        let kind = if ss.is_union {
            TypeKind::Union(sid)
        } else {
            TypeKind::Struct(sid)
        };
        self.types.intern(kind, TypeQuals::default())
    }

    fn resolve_enum_spec(&mut self, es: &EnumSpec) -> TypeId {
        let eid = if let Some(name) = &es.name {
            if let Some(TagEntry::Enum(id)) = self.lookup_tag(name) {
                id
            } else {
                let id = self.types.new_enum(Some(name.clone()));
                self.scopes
                    .last_mut()
                    .unwrap()
                    .tags
                    .insert(name.clone(), TagEntry::Enum(id));
                id
            }
        } else {
            self.types.new_enum(None)
        };

        if let Some(variants) = &es.variants {
            let mut next_val: i32 = 0;
            let mut any_unsigned = false;
            for v in variants {
                let val = if let Some(expr) = &v.value {
                    self.eval_ice(expr).unwrap_or(next_val)
                } else {
                    next_val
                };
                if val > i16::MAX as i32 {
                    any_unsigned = true;
                }
                let ety = if any_unsigned {
                    self.types.ty_u16
                } else {
                    self.types.ty_i16
                };
                self.alloc_sym(
                    v.name.clone(),
                    String::new(),
                    ety,
                    Linkage::Local,
                    SymKind::EnumConst(val),
                    true,
                    false,
                    v.span,
                );
                next_val = val.wrapping_add(1);
            }
            let ed = self.types.enum_def_mut(eid);
            ed.complete = true;
            ed.is_unsigned = any_unsigned;
        }

        self.types.intern(TypeKind::Enum(eid), TypeQuals::default())
    }

    fn apply_declarator(&mut self, base: TypeId, decl: &Declarator) -> TypeId {
        let mut ty = base;
        // `decl.derived` is stored innermost-first (`derived[0]` is what the identifier IS),
        // so applying from outermost (`rev()`) to innermost builds the exact nested C type!
        for d in decl.derived.iter().rev() {
            match d {
                DerivedDecl::Pointer(q) => {
                    ty = self.types.ptr_to_qual(ty, *q);
                }
                DerivedDecl::Array(size_expr, sp) => {
                    let len = if let Some(expr) = size_expr {
                        match self.eval_ice(expr) {
                            Some(n) if n >= 0 && n <= u16::MAX as i32 => Some(n as u16),
                            Some(n) => {
                                self.diags
                                    .error(*sp, format!("invalid array size {}", n));
                                Some(1)
                            }
                            None => {
                                self.diags.error(
                                    *sp,
                                    "variable-length arrays (VLAs) are not supported; array size must be a constant expression",
                                );
                                Some(1)
                            }
                        }
                    } else {
                        None
                    };
                    ty = self.types.array_of(ty, len);
                }
                DerivedDecl::Func {
                    params,
                    variadic,
                    unspecified_params,
                    ..
                } => {
                    let mut p_tys = Vec::new();
                    if params.len() == 1
                        && params[0].decl.as_ref().map_or(true, |d| d.derived.is_empty() && d.name.is_none())
                    {
                        let first_ty = self.resolve_decl_specs(&params[0].specs);
                        if !self.types.is_void(first_ty) {
                            let adj = self.adjust_param_type(first_ty);
                            p_tys.push(adj);
                        }
                    } else {
                        for p in params {
                            let pbase = self.resolve_decl_specs(&p.specs);
                            let pty = if let Some(d) = &p.decl {
                                self.apply_declarator(pbase, d)
                            } else {
                                pbase
                            };
                            let adj = self.adjust_param_type(pty);
                            p_tys.push(adj);
                        }
                    }
                    ty = self
                        .types
                        .func_ty(ty, p_tys, *variadic, *unspecified_params);
                }
            }
        }
        ty
    }

    fn adjust_param_type(&mut self, ty: TypeId) -> TypeId {
        match self.types.kind(ty).clone() {
            TypeKind::Array { elem, .. } => self.types.ptr_to(elem),
            TypeKind::Func { .. } => self.types.ptr_to(ty),
            _ => ty,
        }
    }

    fn resolve_type_name(&mut self, tn: &TypeName) -> TypeId {
        let base = self.resolve_decl_specs(&tn.specs);
        self.apply_declarator(base, &tn.decl)
    }

    // ---- Top-level declarations & function definitions ----

    fn check_top_decl(&mut self, dg: &DeclGroup) {
        let base_ty = self.resolve_decl_specs(&dg.specs);
        let sc = dg.specs.storage;

        for id in &dg.declarators {
            let mut ty = self.apply_declarator(base_ty, &id.decl);
            let Some(name) = id.decl.name.clone() else {
                continue;
            };

            if sc == Some(StorageClass::Typedef) {
                self.alloc_sym(
                    name,
                    String::new(),
                    ty,
                    Linkage::Local,
                    SymKind::Typedef,
                    true,
                    false,
                    id.span,
                );
                continue;
            }

            let is_func = self.types.is_func(ty);
            let linkage = if sc == Some(StorageClass::Static) {
                Linkage::Internal
            } else {
                Linkage::External
            };

            if is_func {
                if let Some(prev) = self.lookup_sym_current(&name) {
                    // Merge prototype redeclaration
                    let prev_sym = &mut self.symbols[prev.0 as usize];
                    if !matches!(prev_sym.kind, SymKind::Func) {
                        self.diags
                            .error(id.span, format!("'{}' redeclared as function", name));
                    } else {
                        if let TypeKind::Func {
                            unspecified_params: true,
                            ..
                        } = self.types.kind(prev_sym.ty)
                        {
                            prev_sym.ty = ty;
                        }
                        if dg.specs.is_inline {
                            prev_sym.is_inline = true;
                        }
                    }
                } else {
                    let asm_name = self.mangle_global(&name, linkage);
                    self.alloc_sym(
                        name,
                        asm_name,
                        ty,
                        linkage,
                        SymKind::Func,
                        false,
                        dg.specs.is_inline,
                        id.span,
                    );
                }
                continue;
            }

            // Complete unsized array from initializer (`int a[] = {1,2,3};` or `char s[] = "hi";`)
            if let Some(init) = &id.init {
                ty = self.complete_array_type_from_init(ty, init);
            }

            let is_extern = sc == Some(StorageClass::Extern) && id.init.is_none();
            let has_init = id.init.is_some();

            // Merge with existing tentative / extern declaration at file scope
            let sym_id = if let Some(prev) = self.lookup_sym_current(&name) {
                let prev_defined = self.symbols[prev.0 as usize].is_defined;
                if prev_defined && has_init {
                    self.diags
                        .error(id.span, format!("redefinition of global '{}'", name));
                }
                // Complete array size if previous was incomplete
                if !self.types.is_complete(self.symbols[prev.0 as usize].ty)
                    && self.types.is_complete(ty)
                {
                    self.symbols[prev.0 as usize].ty = ty;
                } else {
                    ty = self.symbols[prev.0 as usize].ty;
                }
                if has_init {
                    self.symbols[prev.0 as usize].is_defined = true;
                }
                prev
            } else {
                let asm_name = self.mangle_global(&name, linkage);
                self.alloc_sym(
                    name.clone(),
                    asm_name,
                    ty,
                    linkage,
                    SymKind::Var,
                    has_init,
                    false,
                    id.span,
                )
            };

            if is_extern {
                continue;
            }

            if !self.types.is_complete(ty) {
                self.diags
                    .error(id.span, format!("global '{}' has incomplete type", name));
                continue;
            }

            let ginit = if let Some(init) = &id.init {
                self.eval_global_init(ty, init, id.span)
            } else {
                GlobalInit::Zero(self.types.size_of(ty))
            };

            let asm_name = self.symbols[sym_id.0 as usize].asm_name.clone();
            let actual_linkage = self.symbols[sym_id.0 as usize].linkage;
            if let Some(&gidx) = self.global_index.get(&sym_id) {
                if has_init {
                    self.globals[gidx].init = ginit;
                    self.globals[gidx].ty = ty;
                }
            } else {
                let gidx = self.globals.len();
                self.globals.push(TypedGlobal {
                    sym: sym_id,
                    asm_name,
                    ty,
                    linkage: actual_linkage,
                    init: ginit,
                });
                self.global_index.insert(sym_id, gidx);
            }
        }
    }

    fn check_func_def(&mut self, fd: &FuncDef) {
        let base_ty = self.resolve_decl_specs(&fd.specs);
        let func_ty = self.apply_declarator(base_ty, &fd.decl);
        let Some(name) = fd.decl.name.clone() else {
            self.diags.error(fd.span, "function definition missing name");
            return;
        };

        let (ret_ty, param_tys, variadic) = match self.types.kind(func_ty).clone() {
            TypeKind::Func {
                ret,
                params,
                variadic,
                ..
            } => (ret, params, variadic),
            _ => {
                self.diags
                    .error(fd.span, format!("'{}' does not have function type", name));
                return;
            }
        };

        let linkage = if fd.specs.storage == Some(StorageClass::Static) {
            Linkage::Internal
        } else {
            Linkage::External
        };

        let sym_id = if let Some(prev) = self.lookup_sym_current(&name) {
            if self.symbols[prev.0 as usize].is_defined {
                self.diags
                    .error(fd.span, format!("redefinition of function '{}'", name));
            }
            self.symbols[prev.0 as usize].ty = func_ty;
            self.symbols[prev.0 as usize].is_defined = true;
            if fd.specs.is_inline {
                self.symbols[prev.0 as usize].is_inline = true;
            }
            prev
        } else {
            let asm_name = self.mangle_global(&name, linkage);
            self.alloc_sym(
                name.clone(),
                asm_name,
                func_ty,
                linkage,
                SymKind::Func,
                true,
                fd.specs.is_inline,
                fd.span,
            )
        };

        // Extract parameter names from declarator
        let raw_params = fd
            .decl
            .derived
            .iter()
            .find_map(|d| match d {
                DerivedDecl::Func { params, .. } => Some(params.as_slice()),
                _ => None,
            })
            .unwrap_or(&[]);

        self.push_scope();
        self.cur_func_ret = Some(ret_ty);
        self.cur_func_name = Some(name.clone());
        self.cur_func_locals.clear();
        self.defined_labels.clear();
        self.used_labels.clear();

        let mut typed_params = Vec::new();
        for (idx, &pty) in param_tys.iter().enumerate() {
            let pname = raw_params
                .get(idx)
                .and_then(|p| p.decl.as_ref())
                .and_then(|d| d.name.clone())
                .unwrap_or_else(|| format!("__param{}", idx));
            let pspan = raw_params.get(idx).map(|p| p.span).unwrap_or(fd.span);
            let psym = self.alloc_sym(
                pname.clone(),
                pname,
                pty,
                Linkage::Local,
                SymKind::Param,
                true,
                false,
                pspan,
            );
            typed_params.push((psym, pty));
        }

        let body = self.check_stmt(&fd.body);

        for (lbl, lspan) in &self.used_labels {
            if !self.defined_labels.contains(lbl) {
                self.diags
                    .error(*lspan, format!("use of undeclared label '{}'", lbl));
            }
        }

        let locals = std::mem::take(&mut self.cur_func_locals);
        self.cur_func_ret = None;
        self.cur_func_name = None;
        self.pop_scope();

        let sym = &self.symbols[sym_id.0 as usize];
        self.funcs.push(TypedFunc {
            sym: sym_id,
            asm_name: sym.asm_name.clone(),
            ret_ty,
            params: typed_params,
            variadic,
            linkage: sym.linkage,
            is_inline: sym.is_inline,
            locals,
            body,
        });
    }

    // ---- Statements ----

    fn check_stmt(&mut self, stmt: &Stmt) -> TypedStmt {
        let sp = stmt.span;
        let kind = match &stmt.kind {
            StmtKind::Block(items) => {
                self.push_scope();
                let mut out = Vec::new();
                for item in items {
                    match item {
                        BlockItem::Decl(dg) => self.check_local_decl(dg, &mut out),
                        BlockItem::Stmt(s) => out.push(self.check_stmt(s)),
                    }
                }
                self.pop_scope();
                TypedStmtKind::Block(out)
            }
            StmtKind::Expr(e) => TypedStmtKind::Expr(e.as_ref().map(|x| self.check_expr(x))),
            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let c = self.check_cond_expr(cond);
                let t = Box::new(self.check_stmt(then_branch));
                let e = else_branch.as_ref().map(|s| Box::new(self.check_stmt(s)));
                TypedStmtKind::If {
                    cond: c,
                    then_branch: t,
                    else_branch: e,
                }
            }
            StmtKind::While { cond, body } => {
                let c = self.check_cond_expr(cond);
                self.loop_depth += 1;
                let b = Box::new(self.check_stmt(body));
                self.loop_depth -= 1;
                TypedStmtKind::While { cond: c, body: b }
            }
            StmtKind::DoWhile { body, cond } => {
                self.loop_depth += 1;
                let b = Box::new(self.check_stmt(body));
                self.loop_depth -= 1;
                let c = self.check_cond_expr(cond);
                TypedStmtKind::DoWhile { body: b, cond: c }
            }
            StmtKind::For {
                init,
                cond,
                step,
                body,
            } => {
                self.push_scope();
                let tinit = init.as_ref().map(|fi| match fi {
                    ForInit::Decl(dg) => {
                        let mut stmts = Vec::new();
                        self.check_local_decl(dg, &mut stmts);
                        Box::new(TypedStmt {
                            kind: TypedStmtKind::Block(stmts),
                            span: dg.span,
                        })
                    }
                    ForInit::Expr(e) => Box::new(TypedStmt {
                        kind: TypedStmtKind::Expr(Some(self.check_expr(e))),
                        span: e.span,
                    }),
                });
                let tcond = cond.as_ref().map(|c| self.check_cond_expr(c));
                let tstep = step.as_ref().map(|s| self.check_expr(s));
                self.loop_depth += 1;
                let tbody = Box::new(self.check_stmt(body));
                self.loop_depth -= 1;
                self.pop_scope();
                TypedStmtKind::For {
                    init: tinit,
                    cond: tcond,
                    step: tstep,
                    body: tbody,
                }
            }
            StmtKind::Switch { cond, body } => {
                let mut c = self.check_expr_rvalue(cond);
                if !self.types.is_integer(c.ty) {
                    self.diags
                        .error(cond.span, "switch expression must have integer type");
                }
                let promoted = self.types.integer_promote(c.ty);
                c = self.cast_to(c, promoted);
                self.switch_stack.push(SwitchCtx {
                    promoted_ty: promoted,
                    cases: HashSet::new(),
                    case_order: Vec::new(),
                    has_default: false,
                });
                let b = Box::new(self.check_stmt(body));
                let ctx = self.switch_stack.pop().unwrap();
                TypedStmtKind::Switch {
                    cond: c,
                    promoted_ty: promoted,
                    body: b,
                    cases: ctx.case_order,
                    has_default: ctx.has_default,
                }
            }
            StmtKind::Case { expr, body } => {
                let raw = self.eval_ice(expr).unwrap_or(0);
                let val = raw as u16;
                if let Some(sw) = self.switch_stack.last_mut() {
                    let _ = sw.promoted_ty;
                    if !sw.cases.insert(val) {
                        self.diags
                            .error(expr.span, format!("duplicate case value {}", raw));
                    } else {
                        sw.case_order.push(val);
                    }
                } else {
                    self.diags
                        .error(sp, "'case' statement not within a switch");
                }
                let b = Box::new(self.check_stmt(body));
                TypedStmtKind::Case { value: val, body: b }
            }
            StmtKind::Default { body } => {
                if let Some(sw) = self.switch_stack.last_mut() {
                    if sw.has_default {
                        self.diags.error(sp, "multiple 'default' labels in one switch");
                    }
                    sw.has_default = true;
                } else {
                    self.diags
                        .error(sp, "'default' statement not within a switch");
                }
                let b = Box::new(self.check_stmt(body));
                TypedStmtKind::Default { body: b }
            }
            StmtKind::Label { name, body } => {
                if !self.defined_labels.insert(name.clone()) {
                    self.diags
                        .error(sp, format!("duplicate label '{}'", name));
                }
                let b = Box::new(self.check_stmt(body));
                TypedStmtKind::Label {
                    name: name.clone(),
                    body: b,
                }
            }
            StmtKind::Goto(name) => {
                self.used_labels.push((name.clone(), sp));
                TypedStmtKind::Goto(name.clone())
            }
            StmtKind::Break => {
                if self.loop_depth == 0 && self.switch_stack.is_empty() {
                    self.diags
                        .error(sp, "'break' statement not within loop or switch");
                }
                TypedStmtKind::Break
            }
            StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.diags
                        .error(sp, "'continue' statement not within loop");
                }
                TypedStmtKind::Continue
            }
            StmtKind::Return(opt) => {
                let ret_ty = self.cur_func_ret.unwrap_or(self.types.ty_void);
                match (opt, self.types.is_void(ret_ty)) {
                    (None, true) => TypedStmtKind::Return(None),
                    (None, false) => {
                        self.diags
                            .warning(sp, "return with no value in function returning non-void");
                        TypedStmtKind::Return(None)
                    }
                    (Some(e), true) => {
                        let te = self.check_expr(e);
                        if !self.types.is_void(te.ty) {
                            self.diags
                                .error(sp, "return with a value in function returning void");
                        }
                        TypedStmtKind::Return(None)
                    }
                    (Some(e), false) => {
                        let te = self.check_expr_rvalue(e);
                        let conv = self.convert_for_assign(te, ret_ty, sp);
                        TypedStmtKind::Return(Some(conv))
                    }
                }
            }
            StmtKind::InlineAsm(text) => TypedStmtKind::InlineAsm(text.clone()),
        };
        TypedStmt { kind, span: sp }
    }

    fn check_local_decl(&mut self, dg: &DeclGroup, out: &mut Vec<TypedStmt>) {
        let base_ty = self.resolve_decl_specs(&dg.specs);
        let sc = dg.specs.storage;

        for id in &dg.declarators {
            let mut ty = self.apply_declarator(base_ty, &id.decl);
            let Some(name) = id.decl.name.clone() else {
                continue;
            };
            if sc == Some(StorageClass::Typedef) {
                self.alloc_sym(
                    name,
                    String::new(),
                    ty,
                    Linkage::Local,
                    SymKind::Typedef,
                    true,
                    false,
                    id.span,
                );
                continue;
            }
            if let Some(init) = &id.init {
                ty = self.complete_array_type_from_init(ty, init);
            }

            if sc == Some(StorageClass::Extern) || self.types.is_func(ty) {
                let asm_name = self.mangle_global(&name, Linkage::External);
                let kind = if self.types.is_func(ty) {
                    SymKind::Func
                } else {
                    SymKind::Var
                };
                self.alloc_sym(
                    name,
                    asm_name,
                    ty,
                    Linkage::External,
                    kind,
                    false,
                    false,
                    id.span,
                );
                continue;
            }

            if !self.types.is_complete(ty) {
                self.diags
                    .error(id.span, format!("variable '{}' has incomplete type", name));
                continue;
            }

            if sc == Some(StorageClass::Static) {
                let asm_name = self.mangle_block_static(&name);
                let sym = self.alloc_sym(
                    name,
                    asm_name.clone(),
                    ty,
                    Linkage::Internal,
                    SymKind::Var,
                    true,
                    false,
                    id.span,
                );
                let ginit = if let Some(init) = &id.init {
                    self.eval_global_init(ty, init, id.span)
                } else {
                    GlobalInit::Zero(self.types.size_of(ty))
                };
                let gidx = self.globals.len();
                self.globals.push(TypedGlobal {
                    sym,
                    asm_name,
                    ty,
                    linkage: Linkage::Internal,
                    init: ginit,
                });
                self.global_index.insert(sym, gidx);
                continue;
            }

            let sym = self.alloc_sym(
                name.clone(),
                name,
                ty,
                Linkage::Local,
                SymKind::Var,
                true,
                false,
                id.span,
            );
            self.cur_func_locals.push(TypedLocal { sym, ty });

            if let Some(init) = &id.init {
                let linit = self.flatten_local_init(ty, init, id.span);
                out.push(TypedStmt {
                    kind: TypedStmtKind::DeclInit {
                        sym,
                        ty,
                        init: linit,
                    },
                    span: id.span,
                });
            }
        }
    }

    // ---- Initializers ----

    fn complete_array_type_from_init(&mut self, ty: TypeId, init: &Init) -> TypeId {
        let TypeKind::Array { elem, len: None } = *self.types.kind(ty) else {
            return ty;
        };
        if matches!(self.types.kind(elem), TypeKind::Int { bits: 8, .. }) {
            if let Init::Expr(Expr {
                kind: ExprKind::StringLit(bytes),
                ..
            }) = init
            {
                return self.types.array_of(elem, Some((bytes.len() + 1) as u16));
            }
        }
        if let Init::List(items, _) = init {
            let mut max_idx: u16 = 0;
            let mut cur_idx: u16 = 0;
            for item in items {
                if let Some(Designator::Index(idx_e, _)) = item.designators.first() {
                    if let Some(v) = self.eval_ice(idx_e) {
                        if v >= 0 {
                            cur_idx = v as u16;
                        }
                    }
                }
                cur_idx += 1;
                max_idx = max_idx.max(cur_idx);
            }
            return self.types.array_of(elem, Some(max_idx));
        }
        ty
    }

    fn flatten_local_init(&mut self, ty: TypeId, init: &Init, span: Span) -> LocalInit {
        let mut stores = Vec::new();
        let zero_first = match init {
            Init::List(_, _) => true,
            Init::Expr(_) => self.types.is_char_array(ty).is_some(),
        };
        self.flatten_local_init_rec(ty, init, 0, &mut stores, span);
        LocalInit { zero_first, stores }
    }

    fn flatten_local_init_rec(
        &mut self,
        ty: TypeId,
        init: &Init,
        base_off: u16,
        out: &mut Vec<LocalFieldInit>,
        span: Span,
    ) {
        // String literal initializing `char[N]`
        if let Some(arr_len) = self.types.is_char_array(ty) {
            let str_bytes = match init {
                Init::Expr(Expr {
                    kind: ExprKind::StringLit(b),
                    span: sp,
                }) => Some((b.clone(), *sp)),
                Init::List(items, _) if items.len() == 1 && items[0].designators.is_empty() => {
                    if let Init::Expr(Expr {
                        kind: ExprKind::StringLit(b),
                        span: sp,
                    }) = &items[0].init
                    {
                        Some((b.clone(), *sp))
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some((bytes, sp)) = str_bytes {
                let limit = arr_len.unwrap_or((bytes.len() + 1) as u16) as usize;
                for (idx, &b) in bytes.iter().take(limit).enumerate() {
                    out.push(LocalFieldInit {
                        byte_offset: base_off + idx as u16,
                        ty: self.types.ty_u8,
                        bitfield: None,
                        expr: TypedExpr {
                            kind: TypedExprKind::ConstInt(b as u16),
                            ty: self.types.ty_u8,
                            is_lvalue: false,
                            is_volatile: false,
                            span: sp,
                        },
                    });
                }
                return;
            }
        }

        match init {
            Init::Expr(e) => {
                let te = self.check_expr_rvalue(e);
                let conv = self.convert_for_assign(te, ty, e.span);
                out.push(LocalFieldInit {
                    byte_offset: base_off,
                    ty,
                    bitfield: None,
                    expr: conv,
                });
            }
            Init::List(items, _) => match self.types.kind(ty).clone() {
                TypeKind::Array { elem, len } => {
                    let elem_size = self.types.size_of(elem);
                    let max_len = len.unwrap_or(u16::MAX);
                    let mut cur_idx: u16 = 0;
                    for item in items {
                        if !item.designators.is_empty() {
                            if let Some((sub_off, sub_ty, sub_bf)) =
                                self.resolve_designator_path(ty, &item.designators)
                            {
                                if let Designator::Index(ie, _) = &item.designators[0] {
                                    if let Some(v) = self.eval_ice(ie) {
                                        cur_idx = (v as u16).saturating_add(1);
                                    }
                                }
                                if let Some(bf) = sub_bf {
                                    if let Init::Expr(e) = &item.init {
                                        let te = self.check_expr_rvalue(e);
                                        let conv = self.convert_for_assign(te, sub_ty, e.span);
                                        out.push(LocalFieldInit {
                                            byte_offset: base_off + sub_off,
                                            ty: sub_ty,
                                            bitfield: Some(bf),
                                            expr: conv,
                                        });
                                    }
                                } else {
                                    self.flatten_local_init_rec(
                                        sub_ty,
                                        &item.init,
                                        base_off + sub_off,
                                        out,
                                        item.span,
                                    );
                                }
                            }
                            continue;
                        }
                        if cur_idx < max_len {
                            self.flatten_local_init_rec(
                                elem,
                                &item.init,
                                base_off + cur_idx * elem_size,
                                out,
                                item.span,
                            );
                        }
                        cur_idx += 1;
                    }
                }
                TypeKind::Struct(sid) | TypeKind::Union(sid) => {
                    let fields = self.types.struct_def(sid).fields.clone();
                    let is_union = self.types.struct_def(sid).is_union;
                    let mut cur_fidx: usize = 0;
                    for item in items {
                        if !item.designators.is_empty() {
                            if let Some((sub_off, sub_ty, sub_bf)) =
                                self.resolve_designator_path(ty, &item.designators)
                            {
                                if let Designator::Field(fname, _) = &item.designators[0] {
                                    if let Some(pos) = fields
                                        .iter()
                                        .position(|f| f.name.as_deref() == Some(fname.as_str()))
                                    {
                                        cur_fidx = pos + 1;
                                    }
                                }
                                if let Some(bf) = sub_bf {
                                    if let Init::Expr(e) = &item.init {
                                        let te = self.check_expr_rvalue(e);
                                        let conv = self.convert_for_assign(te, sub_ty, e.span);
                                        out.push(LocalFieldInit {
                                            byte_offset: base_off + sub_off,
                                            ty: sub_ty,
                                            bitfield: Some(bf),
                                            expr: conv,
                                        });
                                    }
                                } else {
                                    self.flatten_local_init_rec(
                                        sub_ty,
                                        &item.init,
                                        base_off + sub_off,
                                        out,
                                        item.span,
                                    );
                                }
                            }
                            continue;
                        }
                        if cur_fidx < fields.len() {
                            let f = &fields[cur_fidx];
                            if let Some(bf) = f.bitfield {
                                if let Init::Expr(e) = &item.init {
                                    let te = self.check_expr_rvalue(e);
                                    let conv = self.convert_for_assign(te, f.ty, e.span);
                                    out.push(LocalFieldInit {
                                        byte_offset: base_off + f.byte_offset,
                                        ty: f.ty,
                                        bitfield: Some(bf),
                                        expr: conv,
                                    });
                                }
                            } else {
                                self.flatten_local_init_rec(
                                    f.ty,
                                    &item.init,
                                    base_off + f.byte_offset,
                                    out,
                                    item.span,
                                );
                            }
                            cur_fidx += 1;
                            if is_union {
                                break;
                            }
                        }
                    }
                }
                _ => {
                    // Scalar initialized with `{ expr }`
                    if let Some(first) = items.first() {
                        self.flatten_local_init_rec(ty, &first.init, base_off, out, span);
                    }
                }
            },
        }
    }

    fn resolve_designator_path(
        &mut self,
        root_ty: TypeId,
        designators: &[Designator],
    ) -> Option<(u16, TypeId, Option<BitfieldLayout>)> {
        let mut cur_ty = root_ty;
        let mut off: u16 = 0;
        let mut last_bf = None;
        for d in designators {
            last_bf = None;
            match d {
                Designator::Field(name, sp) => match *self.types.kind(cur_ty) {
                    TypeKind::Struct(sid) | TypeKind::Union(sid) => {
                        if let Some(fl) = self.types.find_field(sid, name) {
                            off += fl.byte_offset;
                            cur_ty = fl.ty;
                            last_bf = fl.bitfield;
                        } else {
                            self.diags
                                .error(*sp, format!("no field '{}' in struct/union", name));
                            return None;
                        }
                    }
                    _ => {
                        self.diags
                            .error(*sp, "field designator on non-struct/union type");
                        return None;
                    }
                },
                Designator::Index(expr, sp) => match *self.types.kind(cur_ty) {
                    TypeKind::Array { elem, .. } => {
                        let idx = self.eval_ice(expr).unwrap_or(0);
                        if idx < 0 {
                            self.diags
                                .error(*sp, "negative array index in designator");
                            return None;
                        }
                        off += (idx as u16).saturating_mul(self.types.size_of(elem));
                        cur_ty = elem;
                    }
                    _ => {
                        self.diags.error(*sp, "index designator on non-array type");
                        return None;
                    }
                },
            }
        }
        Some((off, cur_ty, last_bf))
    }

    fn eval_global_init(&mut self, ty: TypeId, init: &Init, span: Span) -> GlobalInit {
        let total = self.types.size_of(ty) as usize;
        let mut bytes = vec![0u8; total];
        let mut relocs: HashMap<usize, (String, i16)> = HashMap::new();
        self.fill_global_init_rec(ty, init, 0, &mut bytes, &mut relocs, span);

        if relocs.is_empty() && bytes.iter().all(|&b| b == 0) {
            return GlobalInit::Zero(total as u16);
        }

        let mut chunks = Vec::new();
        let mut i = 0;
        let mut cur_bytes = Vec::new();
        while i < total {
            if let Some((sym, addend)) = relocs.get(&i) {
                if !cur_bytes.is_empty() {
                    chunks.push(InitChunk::Bytes(std::mem::take(&mut cur_bytes)));
                }
                chunks.push(InitChunk::Reloc {
                    sym: sym.clone(),
                    addend: *addend,
                });
                i += 2;
            } else {
                cur_bytes.push(bytes[i]);
                i += 1;
            }
        }
        if !cur_bytes.is_empty() {
            chunks.push(InitChunk::Bytes(cur_bytes));
        }
        GlobalInit::Data(chunks)
    }

    fn fill_global_init_rec(
        &mut self,
        ty: TypeId,
        init: &Init,
        base_off: usize,
        bytes: &mut [u8],
        relocs: &mut HashMap<usize, (String, i16)>,
        span: Span,
    ) {
        // String literal initializing `char[N]`
        if let Some(arr_len) = self.types.is_char_array(ty) {
            let str_bytes = match init {
                Init::Expr(Expr {
                    kind: ExprKind::StringLit(b),
                    ..
                }) => Some(b.clone()),
                Init::List(items, _) if items.len() == 1 && items[0].designators.is_empty() => {
                    if let Init::Expr(Expr {
                        kind: ExprKind::StringLit(b),
                        ..
                    }) = &items[0].init
                    {
                        Some(b.clone())
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(b) = str_bytes {
                let limit = arr_len.unwrap_or((b.len() + 1) as u16) as usize;
                for (i, &ch) in b.iter().take(limit).enumerate() {
                    if base_off + i < bytes.len() {
                        bytes[base_off + i] = ch;
                    }
                }
                return;
            }
        }

        match init {
            Init::Expr(e) => {
                self.eval_global_scalar(ty, None, e, base_off, bytes, relocs);
            }
            Init::List(items, _) => match self.types.kind(ty).clone() {
                TypeKind::Array { elem, len } => {
                    let esz = self.types.size_of(elem) as usize;
                    let max_len = len.unwrap_or(u16::MAX) as usize;
                    let mut idx = 0usize;
                    for item in items {
                        if !item.designators.is_empty() {
                            if let Some((sub_off, sub_ty, sub_bf)) =
                                self.resolve_designator_path(ty, &item.designators)
                            {
                                if let Designator::Index(ie, _) = &item.designators[0] {
                                    if let Some(v) = self.eval_ice(ie) {
                                        idx = (v as usize).saturating_add(1);
                                    }
                                }
                                if let Some(bf) = sub_bf {
                                    if let Init::Expr(e) = &item.init {
                                        self.eval_global_scalar(
                                            sub_ty,
                                            Some(bf),
                                            e,
                                            base_off + sub_off as usize,
                                            bytes,
                                            relocs,
                                        );
                                    }
                                } else {
                                    self.fill_global_init_rec(
                                        sub_ty,
                                        &item.init,
                                        base_off + sub_off as usize,
                                        bytes,
                                        relocs,
                                        item.span,
                                    );
                                }
                            }
                            continue;
                        }
                        if idx < max_len {
                            self.fill_global_init_rec(
                                elem,
                                &item.init,
                                base_off + idx * esz,
                                bytes,
                                relocs,
                                item.span,
                            );
                        }
                        idx += 1;
                    }
                }
                TypeKind::Struct(sid) | TypeKind::Union(sid) => {
                    let fields = self.types.struct_def(sid).fields.clone();
                    let is_union = self.types.struct_def(sid).is_union;
                    let mut fidx = 0usize;
                    for item in items {
                        if !item.designators.is_empty() {
                            if let Some((sub_off, sub_ty, sub_bf)) =
                                self.resolve_designator_path(ty, &item.designators)
                            {
                                if let Designator::Field(fname, _) = &item.designators[0] {
                                    if let Some(pos) = fields
                                        .iter()
                                        .position(|f| f.name.as_deref() == Some(fname.as_str()))
                                    {
                                        fidx = pos + 1;
                                    }
                                }
                                if let Some(bf) = sub_bf {
                                    if let Init::Expr(e) = &item.init {
                                        self.eval_global_scalar(
                                            sub_ty,
                                            Some(bf),
                                            e,
                                            base_off + sub_off as usize,
                                            bytes,
                                            relocs,
                                        );
                                    }
                                } else {
                                    self.fill_global_init_rec(
                                        sub_ty,
                                        &item.init,
                                        base_off + sub_off as usize,
                                        bytes,
                                        relocs,
                                        item.span,
                                    );
                                }
                            }
                            continue;
                        }
                        if fidx < fields.len() {
                            let f = &fields[fidx];
                            if let Some(bf) = f.bitfield {
                                if let Init::Expr(e) = &item.init {
                                    self.eval_global_scalar(
                                        f.ty,
                                        Some(bf),
                                        e,
                                        base_off + f.byte_offset as usize,
                                        bytes,
                                        relocs,
                                    );
                                }
                            } else {
                                self.fill_global_init_rec(
                                    f.ty,
                                    &item.init,
                                    base_off + f.byte_offset as usize,
                                    bytes,
                                    relocs,
                                    item.span,
                                );
                            }
                            fidx += 1;
                            if is_union {
                                break;
                            }
                        }
                    }
                }
                _ => {
                    if let Some(first) = items.first() {
                        self.fill_global_init_rec(ty, &first.init, base_off, bytes, relocs, span);
                    }
                }
            },
        }
    }

    fn eval_global_scalar(
        &mut self,
        ty: TypeId,
        bf: Option<BitfieldLayout>,
        expr: &Expr,
        off: usize,
        bytes: &mut [u8],
        relocs: &mut HashMap<usize, (String, i16)>,
    ) {
        if let Some(bf) = bf {
            let v = self.eval_ice(expr).unwrap_or_else(|| {
                self.diags
                    .error(expr.span, "static bitfield initializer must be constant");
                0
            }) as u16;
            let mask: u16 = if bf.bit_width >= 16 {
                0xFFFF
            } else {
                (1u16 << bf.bit_width) - 1
            };
            let shifted = (v & mask) << bf.bit_offset;
            let unit_sz = self.types.size_of(bf.unit_ty) as usize;
            if unit_sz == 1 && off < bytes.len() {
                bytes[off] = (bytes[off] & !((mask << bf.bit_offset) as u8)) | (shifted as u8);
            } else if unit_sz == 2 && off + 1 < bytes.len() {
                let cur = u16::from_le_bytes([bytes[off], bytes[off + 1]]);
                let next = (cur & !(mask << bf.bit_offset)) | shifted;
                let le = next.to_le_bytes();
                bytes[off] = le[0];
                bytes[off + 1] = le[1];
            }
            return;
        }

        if let Some((sym, addend)) = self.eval_const_addr(expr) {
            if self.types.size_of(ty) == 2 && off + 1 < bytes.len() {
                relocs.insert(off, (sym, addend));
            } else {
                self.diags
                    .error(expr.span, "address initializer requires 16-bit pointer/word");
            }
            return;
        }

        let Some(v) = self.eval_ice(expr) else {
            self.diags
                .error(expr.span, "global/static initializer is not a compile-time constant");
            return;
        };
        let v = if self.types.is_bool(ty) {
            if v != 0 { 1 } else { 0 }
        } else {
            v as u16
        };
        match self.types.size_of(ty) {
            1 if off < bytes.len() => bytes[off] = v as u8,
            2 if off + 1 < bytes.len() => {
                let le = v.to_le_bytes();
                bytes[off] = le[0];
                bytes[off + 1] = le[1];
            }
            _ => {}
        }
    }

    fn eval_const_addr(&mut self, expr: &Expr) -> Option<(String, i16)> {
        match &expr.kind {
            ExprKind::StringLit(b) => {
                let id = self.intern_string(b.clone());
                Some((Self::string_label(id), 0))
            }
            ExprKind::Ident(name) => {
                let sid = self.lookup_sym(name)?;
                let sym = &self.symbols[sid.0 as usize];
                if matches!(sym.kind, SymKind::Func)
                    || (matches!(sym.kind, SymKind::Var)
                        && sym.linkage != Linkage::Local
                        && self.types.is_array(sym.ty))
                {
                    Some((sym.asm_name.clone(), 0))
                } else {
                    None
                }
            }
            ExprKind::Unary {
                op: UnaryOp::AddrOf,
                expr: inner,
            } => match &inner.kind {
                ExprKind::Ident(name) => {
                    let sid = self.lookup_sym(name)?;
                    let sym = &self.symbols[sid.0 as usize];
                    if sym.linkage != Linkage::Local {
                        Some((sym.asm_name.clone(), 0))
                    } else {
                        None
                    }
                }
                ExprKind::Index { base, index } => {
                    let (sym, base_add) = self.eval_const_addr(base)?;
                    let idx = self.eval_ice(index)?;
                    let bty = self.peek_expr_type(base)?;
                    let elem = match *self.types.kind(bty) {
                        TypeKind::Array { elem, .. } | TypeKind::Pointer { pointee: elem, .. } => {
                            elem
                        }
                        _ => return None,
                    };
                    let esz = self.types.size_of(elem) as i16;
                    Some((sym, base_add.wrapping_add((idx as i16).wrapping_mul(esz))))
                }
                _ => None,
            },
            ExprKind::Binary { op, lhs, rhs } if matches!(op, BinaryOp::Add | BinaryOp::Sub) => {
                if let Some((sym, a)) = self.eval_const_addr(lhs) {
                    let off = self.eval_ice(rhs)? as i16;
                    let scale = self
                        .peek_expr_type(lhs)
                        .and_then(|t| match *self.types.kind(t) {
                            TypeKind::Array { elem, .. }
                            | TypeKind::Pointer { pointee: elem, .. } => {
                                Some(self.types.size_of(elem).max(1) as i16)
                            }
                            _ => None,
                        })
                        .unwrap_or(1);
                    let delta = off.wrapping_mul(scale);
                    let next = if *op == BinaryOp::Add {
                        a.wrapping_add(delta)
                    } else {
                        a.wrapping_sub(delta)
                    };
                    return Some((sym, next));
                }
                None
            }
            ExprKind::Cast { expr: inner, .. } => self.eval_const_addr(inner),
            _ => None,
        }
    }

    fn peek_expr_type(&mut self, expr: &Expr) -> Option<TypeId> {
        match &expr.kind {
            ExprKind::Ident(name) => Some(self.symbols[self.lookup_sym(name)?.0 as usize].ty),
            ExprKind::StringLit(_) => Some(self.types.ty_char_ptr),
            ExprKind::Cast { ty, .. } => Some(self.resolve_type_name(ty)),
            _ => None,
        }
    }

    // ---- Integer Constant Expressions (ICE) ----

    fn eval_ice(&mut self, expr: &Expr) -> Option<i32> {
        match &expr.kind {
            ExprKind::IntLit { value, suffix, .. } => {
                if matches!(
                    suffix,
                    IntSuffix::L | IntSuffix::UL | IntSuffix::LL | IntSuffix::ULL
                ) {
                    self.diags
                        .error(expr.span, "'long' integer literal suffix is not supported in v1");
                }
                Some(*value as i32)
            }
            ExprKind::CharLit(c) => Some(*c as i32),
            ExprKind::Ident(name) => {
                let sid = self.lookup_sym(name)?;
                if let SymKind::EnumConst(v) = self.symbols[sid.0 as usize].kind {
                    Some(v)
                } else {
                    None
                }
            }
            ExprKind::SizeofType(tn) => {
                let ty = self.resolve_type_name(tn);
                Some(self.types.size_of(ty) as i32)
            }
            ExprKind::SizeofExpr(inner) => {
                let prev = self.in_unevaluated;
                self.in_unevaluated = true;
                let te = self.check_expr(inner);
                self.in_unevaluated = prev;
                if matches!(
                    te.kind,
                    TypedExprKind::Member {
                        bitfield: Some(_),
                        ..
                    }
                ) {
                    self.diags.error(expr.span, "cannot apply 'sizeof' to a bitfield");
                }
                Some(self.types.size_of(te.ty) as i32)
            }
            ExprKind::BuiltinOffsetof { ty, steps } => {
                let root = self.resolve_type_name(ty);
                let mut cur_ty = root;
                let mut off: u16 = 0;
                for st in steps {
                    match st {
                        OffsetofStep::Field(name, sp) => match *self.types.kind(cur_ty) {
                            TypeKind::Struct(sid) | TypeKind::Union(sid) => {
                                let fl = self.types.find_field(sid, name)?;
                                if fl.bitfield.is_some() {
                                    self.diags.error(*sp, "cannot apply offsetof to a bitfield");
                                    return None;
                                }
                                off += fl.byte_offset;
                                cur_ty = fl.ty;
                            }
                            _ => {
                                self.diags.error(*sp, "offsetof requires struct or union type");
                                return None;
                            }
                        },
                        OffsetofStep::Index(ie, sp) => match *self.types.kind(cur_ty) {
                            TypeKind::Array { elem, .. } => {
                                let idx = self.eval_ice(ie)?;
                                if idx < 0 {
                                    self.diags.error(*sp, "negative index in offsetof");
                                    return None;
                                }
                                off += (idx as u16).saturating_mul(self.types.size_of(elem));
                                cur_ty = elem;
                            }
                            _ => return None,
                        },
                    }
                }
                Some(off as i32)
            }
            ExprKind::Cast { ty, expr: inner } => {
                let target = self.resolve_type_name(ty);
                let v = self.eval_ice(inner)?;
                Some(self.truncate_const(v, target))
            }
            ExprKind::Unary { op, expr: inner } => {
                let v = self.eval_ice(inner)?;
                match op {
                    UnaryOp::Plus => Some(v),
                    UnaryOp::Neg => Some(v.wrapping_neg()),
                    UnaryOp::BitNot => Some(!v),
                    UnaryOp::LogNot => Some(if v == 0 { 1 } else { 0 }),
                    _ => None,
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let l = self.eval_ice(lhs)?;
                if *op == BinaryOp::LogAnd {
                    return Some(if l != 0 && self.eval_ice(rhs)? != 0 { 1 } else { 0 });
                }
                if *op == BinaryOp::LogOr {
                    return Some(if l != 0 || self.eval_ice(rhs)? != 0 { 1 } else { 0 });
                }
                let r = self.eval_ice(rhs)?;
                Some(match op {
                    BinaryOp::Add => l.wrapping_add(r),
                    BinaryOp::Sub => l.wrapping_sub(r),
                    BinaryOp::Mul => l.wrapping_mul(r),
                    BinaryOp::Div => {
                        if r == 0 {
                            self.diags.error(expr.span, "division by zero in constant expression");
                            return None;
                        }
                        l.wrapping_div(r)
                    }
                    BinaryOp::Mod => {
                        if r == 0 {
                            self.diags.error(expr.span, "modulo by zero in constant expression");
                            return None;
                        }
                        l.wrapping_rem(r)
                    }
                    BinaryOp::Shl => l.wrapping_shl((r as u32) & 31),
                    BinaryOp::Shr => l.wrapping_shr((r as u32) & 31),
                    BinaryOp::Lt => (l < r) as i32,
                    BinaryOp::Le => (l <= r) as i32,
                    BinaryOp::Gt => (l > r) as i32,
                    BinaryOp::Ge => (l >= r) as i32,
                    BinaryOp::Eq => (l == r) as i32,
                    BinaryOp::Ne => (l != r) as i32,
                    BinaryOp::BitAnd => l & r,
                    BinaryOp::BitXor => l ^ r,
                    BinaryOp::BitOr => l | r,
                    BinaryOp::LogAnd | BinaryOp::LogOr => unreachable!(),
                })
            }
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                if self.eval_ice(cond)? != 0 {
                    self.eval_ice(then_expr)
                } else {
                    self.eval_ice(else_expr)
                }
            }
            _ => None,
        }
    }

    fn truncate_const(&self, v: i32, ty: TypeId) -> i32 {
        match *self.types.kind(ty) {
            TypeKind::Bool => (v != 0) as i32,
            TypeKind::Int { bits: 8, signed: true } => (v as i8) as i32,
            TypeKind::Int { bits: 8, signed: false } => (v as u8) as i32,
            TypeKind::Int { bits: 16, signed: true } => (v as i16) as i32,
            TypeKind::Int { bits: 16, signed: false } | TypeKind::Pointer { .. } => (v as u16) as i32,
            _ => v,
        }
    }

    // ---- Expressions ----

    fn check_cond_expr(&mut self, expr: &Expr) -> TypedExpr {
        let te = self.check_expr_rvalue(expr);
        if !self.types.is_scalar(te.ty) {
            self.diags
                .error(expr.span, "condition must have scalar type");
        }
        te
    }

    fn check_expr_rvalue(&mut self, expr: &Expr) -> TypedExpr {
        let te = self.check_expr(expr);
        self.decay_rvalue(te)
    }

    fn decay_rvalue(&mut self, te: TypedExpr) -> TypedExpr {
        let decayed = self.types.decay(te.ty);
        if decayed != te.ty {
            TypedExpr {
                ty: decayed,
                is_lvalue: false,
                is_volatile: false,
                span: te.span,
                kind: TypedExprKind::Cast { expr: Box::new(te) },
            }
        } else {
            te
        }
    }

    fn cast_to(&mut self, te: TypedExpr, target: TypeId) -> TypedExpr {
        let src_u = self.types.unqualified(te.ty);
        let dst_u = self.types.unqualified(target);
        if src_u == dst_u {
            return te;
        }
        let sp = te.span;
        TypedExpr {
            kind: TypedExprKind::Cast { expr: Box::new(te) },
            ty: dst_u,
            is_lvalue: false,
            is_volatile: false,
            span: sp,
        }
    }

    fn convert_for_assign(&mut self, te: TypedExpr, target: TypeId, sp: Span) -> TypedExpr {
        let te = self.decay_rvalue(te);
        let src_u = self.types.unqualified(te.ty);
        let dst_u = self.types.unqualified(target);
        if src_u == dst_u {
            return te;
        }
        if self.types.is_scalar(src_u) && self.types.is_scalar(dst_u) {
            return self.cast_to(te, dst_u);
        }
        self.diags
            .error(sp, "incompatible types in assignment/initialization");
        te
    }

    fn check_expr(&mut self, expr: &Expr) -> TypedExpr {
        let sp = expr.span;
        match &expr.kind {
            ExprKind::IntLit { value, suffix, .. } => {
                if matches!(
                    suffix,
                    IntSuffix::L | IntSuffix::UL | IntSuffix::LL | IntSuffix::ULL
                ) {
                    self.diags
                        .error(sp, "'long' integer literal suffix is not supported in v1");
                }
                if *value > u16::MAX as u64 {
                    self.diags.warning(
                        sp,
                        format!("integer literal {} exceeds 16-bit range", value),
                    );
                }
                // IP16 rule: unsuffixed 32768..=65535 promotes to unsigned int
                let ty = if *suffix == IntSuffix::U || *value > i16::MAX as u64 {
                    self.types.ty_u16
                } else {
                    self.types.ty_i16
                };
                TypedExpr {
                    kind: TypedExprKind::ConstInt(*value as u16),
                    ty,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                }
            }
            ExprKind::FloatLit(s) => {
                self.diags.error(
                    sp,
                    format!("floating-point constant '{}' is not supported in v1", s),
                );
                TypedExpr {
                    kind: TypedExprKind::ConstInt(0),
                    ty: self.types.ty_i16,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                }
            }
            ExprKind::CharLit(c) => TypedExpr {
                kind: TypedExprKind::ConstInt(*c as u16),
                ty: self.types.ty_i16, // C char constant has type `int`
                is_lvalue: false,
                is_volatile: false,
                span: sp,
            },
            ExprKind::StringLit(bytes) => {
                let len = (bytes.len() + 1) as u16;
                let sid = self.intern_string(bytes.clone());
                let arr_ty = self.types.array_of(self.types.ty_i8, Some(len));
                TypedExpr {
                    kind: TypedExprKind::StringLit(sid),
                    ty: arr_ty,
                    is_lvalue: true,
                    is_volatile: false,
                    span: sp,
                }
            }
            ExprKind::Ident(name) => {
                if let Some(sid) = self.lookup_sym(name) {
                    let sym = self.symbols[sid.0 as usize].clone();
                    match sym.kind {
                        SymKind::EnumConst(v) => TypedExpr {
                            kind: TypedExprKind::ConstInt(v as u16),
                            ty: sym.ty,
                            is_lvalue: false,
                            is_volatile: false,
                            span: sp,
                        },
                        SymKind::Var | SymKind::Param => TypedExpr {
                            kind: TypedExprKind::Var(sid),
                            ty: sym.ty,
                            is_lvalue: !self.types.is_array(sym.ty),
                            is_volatile: self.types.quals(sym.ty).is_volatile,
                            span: sp,
                        },
                        SymKind::Func => TypedExpr {
                            kind: TypedExprKind::Var(sid),
                            ty: sym.ty,
                            is_lvalue: false,
                            is_volatile: false,
                            span: sp,
                        },
                        SymKind::Typedef => {
                            self.diags
                                .error(sp, format!("typedef '{}' used as value", name));
                            TypedExpr {
                                kind: TypedExprKind::ConstInt(0),
                                ty: self.types.ty_i16,
                                is_lvalue: false,
                                is_volatile: false,
                                span: sp,
                            }
                        }
                    }
                } else {
                    self.diags
                        .error(sp, format!("use of undeclared identifier '{}'", name));
                    TypedExpr {
                        kind: TypedExprKind::ConstInt(0),
                        ty: self.types.ty_i16,
                        is_lvalue: false,
                        is_volatile: false,
                        span: sp,
                    }
                }
            }
            ExprKind::SizeofType(tn) => {
                let ty = self.resolve_type_name(tn);
                if !self.types.is_complete(ty) {
                    self.diags
                        .error(sp, "invalid application of 'sizeof' to incomplete type");
                }
                TypedExpr {
                    kind: TypedExprKind::ConstInt(self.types.size_of(ty)),
                    ty: self.types.ty_u16,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                }
            }
            ExprKind::SizeofExpr(inner) => {
                let prev = self.in_unevaluated;
                self.in_unevaluated = true;
                let te = self.check_expr(inner);
                self.in_unevaluated = prev;
                if matches!(
                    te.kind,
                    TypedExprKind::Member {
                        bitfield: Some(_),
                        ..
                    }
                ) {
                    self.diags
                        .error(sp, "cannot apply 'sizeof' to a bitfield");
                }
                TypedExpr {
                    kind: TypedExprKind::ConstInt(self.types.size_of(te.ty)),
                    ty: self.types.ty_u16,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                }
            }
            ExprKind::BuiltinOffsetof { .. } => {
                let v = self.eval_ice(expr).unwrap_or(0) as u16;
                TypedExpr {
                    kind: TypedExprKind::ConstInt(v),
                    ty: self.types.ty_u16,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                }
            }
            ExprKind::BuiltinVaStart { ap, last_param: _ } => {
                let tap = self.check_expr(ap);
                if !tap.is_lvalue {
                    self.diags
                        .error(ap.span, "first argument to va_start must be an lvalue");
                }
                TypedExpr {
                    kind: TypedExprKind::VaStart { ap: Box::new(tap) },
                    ty: self.types.ty_void,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                }
            }
            ExprKind::Cast { ty, expr: inner } => {
                let target = self.resolve_type_name(ty);
                let te = self.check_expr_rvalue(inner);
                TypedExpr {
                    kind: TypedExprKind::Cast { expr: Box::new(te) },
                    ty: target,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                }
            }
            ExprKind::CompoundLit { ty, items } => {
                let mut target = self.resolve_type_name(ty);
                let init_ast = Init::List(items.clone(), sp);
                target = self.complete_array_type_from_init(target, &init_ast);
                let sym = self.alloc_sym(
                    String::new(),
                    String::new(),
                    target,
                    Linkage::Local,
                    SymKind::Var,
                    true,
                    false,
                    sp,
                );
                if !self.is_file_scope() {
                    self.cur_func_locals.push(TypedLocal { sym, ty: target });
                }
                let linit = self.flatten_local_init(target, &init_ast, sp);
                TypedExpr {
                    kind: TypedExprKind::CompoundLit { sym, init: linit },
                    ty: target,
                    is_lvalue: true,
                    is_volatile: self.types.quals(target).is_volatile,
                    span: sp,
                }
            }
            ExprKind::Unary { op, expr: inner } => match op {
                UnaryOp::AddrOf => {
                    let te = self.check_expr(inner);
                    if matches!(
                        te.kind,
                        TypedExprKind::Member {
                            bitfield: Some(_),
                            ..
                        }
                    ) {
                        self.diags
                            .error(sp, "cannot take address of a bitfield");
                    } else if !te.is_lvalue && !self.types.is_array(te.ty) && !self.types.is_func(te.ty) {
                        self.diags.error(sp, "cannot take address of rvalue");
                    }
                    let ptr_ty = self.types.ptr_to(te.ty);
                    TypedExpr {
                        kind: TypedExprKind::Unary {
                            op: UnaryOp::AddrOf,
                            expr: Box::new(te),
                        },
                        ty: ptr_ty,
                        is_lvalue: false,
                        is_volatile: false,
                        span: sp,
                    }
                }
                UnaryOp::Deref => {
                    let te = self.check_expr_rvalue(inner);
                    let pointee = match self.types.pointee(te.ty) {
                        Some(p) => p,
                        None => {
                            self.diags.error(sp, "cannot dereference non-pointer type");
                            self.types.ty_i16
                        }
                    };
                    let is_vol = self.types.quals(pointee).is_volatile;
                    let is_lv = !self.types.is_array(pointee) && !self.types.is_func(pointee);
                    TypedExpr {
                        kind: TypedExprKind::Unary {
                            op: UnaryOp::Deref,
                            expr: Box::new(te),
                        },
                        ty: pointee,
                        is_lvalue: is_lv,
                        is_volatile: is_vol,
                        span: sp,
                    }
                }
                UnaryOp::PreInc | UnaryOp::PreDec => {
                    let te = self.check_expr(inner);
                    if !te.is_lvalue {
                        self.diags.error(sp, "operand of ++/-- must be an lvalue");
                    }
                    let step = self.inc_step(te.ty);
                    let ty = te.ty;
                    TypedExpr {
                        kind: TypedExprKind::PreIncDec {
                            is_inc: *op == UnaryOp::PreInc,
                            expr: Box::new(te),
                            step,
                        },
                        ty,
                        is_lvalue: false,
                        is_volatile: false,
                        span: sp,
                    }
                }
                UnaryOp::Plus | UnaryOp::Neg | UnaryOp::BitNot => {
                    let te = self.check_expr_rvalue(inner);
                    let pty = self.types.integer_promote(te.ty);
                    let te = self.cast_to(te, pty);
                    TypedExpr {
                        kind: TypedExprKind::Unary {
                            op: *op,
                            expr: Box::new(te),
                        },
                        ty: pty,
                        is_lvalue: false,
                        is_volatile: false,
                        span: sp,
                    }
                }
                UnaryOp::LogNot => {
                    let te = self.check_cond_expr(inner);
                    TypedExpr {
                        kind: TypedExprKind::Unary {
                            op: UnaryOp::LogNot,
                            expr: Box::new(te),
                        },
                        ty: self.types.ty_i16,
                        is_lvalue: false,
                        is_volatile: false,
                        span: sp,
                    }
                }
            },
            ExprKind::PostInc(inner) | ExprKind::PostDec(inner) => {
                let is_inc = matches!(expr.kind, ExprKind::PostInc(_));
                let te = self.check_expr(inner);
                if !te.is_lvalue {
                    self.diags.error(sp, "operand of postfix ++/-- must be an lvalue");
                }
                let step = self.inc_step(te.ty);
                let ty = te.ty;
                TypedExpr {
                    kind: TypedExprKind::PostIncDec {
                        is_inc,
                        expr: Box::new(te),
                        step,
                    },
                    ty,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                }
            }
            ExprKind::Index { base, index } => {
                let b = self.check_expr_rvalue(base);
                let i = self.check_expr_rvalue(index);
                let (ptr_e, idx_e) = if self.types.is_pointer(b.ty) {
                    (b, i)
                } else if self.types.is_pointer(i.ty) {
                    (i, b)
                } else {
                    self.diags
                        .error(sp, "subscripted value is neither array nor pointer");
                    return TypedExpr {
                        kind: TypedExprKind::ConstInt(0),
                        ty: self.types.ty_i16,
                        is_lvalue: false,
                        is_volatile: false,
                        span: sp,
                    };
                };
                let pointee = self.types.pointee(ptr_e.ty).unwrap();
                let elem_size = self.types.size_of(pointee).max(1);
                let idx_ty = self.types.integer_promote(idx_e.ty);
                let idx_conv = self.cast_to(idx_e, idx_ty);
                let ptr_ty = ptr_e.ty;
                let addr = TypedExpr {
                    kind: TypedExprKind::PtrArith {
                        op: BinaryOp::Add,
                        lhs: Box::new(ptr_e),
                        rhs: Box::new(idx_conv),
                        elem_size,
                    },
                    ty: ptr_ty,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                };
                let is_vol = self.types.quals(pointee).is_volatile;
                let is_lv = !self.types.is_array(pointee) && !self.types.is_func(pointee);
                TypedExpr {
                    kind: TypedExprKind::Unary {
                        op: UnaryOp::Deref,
                        expr: Box::new(addr),
                    },
                    ty: pointee,
                    is_lvalue: is_lv,
                    is_volatile: is_vol,
                    span: sp,
                }
            }
            ExprKind::Member { base, field } => {
                let te = self.check_expr(base);
                self.check_member_access(te, field, false, sp)
            }
            ExprKind::PtrMember { base, field } => {
                let te = self.check_expr_rvalue(base);
                self.check_member_access(te, field, true, sp)
            }
            ExprKind::Binary { op, lhs, rhs } => self.check_binary(*op, lhs, rhs, sp),
            ExprKind::Assign { op, lhs, rhs } => self.check_assign(*op, lhs, rhs, sp),
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                let c = self.check_cond_expr(cond);
                let t = self.check_expr_rvalue(then_expr);
                let e = self.check_expr_rvalue(else_expr);
                let res_ty = if self.types.is_void(t.ty) || self.types.is_void(e.ty) {
                    self.types.ty_void
                } else if self.types.is_integer(t.ty) && self.types.is_integer(e.ty) {
                    self.types.usual_arith_conv(t.ty, e.ty)
                } else if self.types.is_pointer(t.ty) {
                    t.ty
                } else if self.types.is_pointer(e.ty) {
                    e.ty
                } else {
                    t.ty
                };
                let t = if !self.types.is_void(res_ty) {
                    self.cast_to(t, res_ty)
                } else {
                    t
                };
                let e = if !self.types.is_void(res_ty) {
                    self.cast_to(e, res_ty)
                } else {
                    e
                };
                TypedExpr {
                    kind: TypedExprKind::Ternary {
                        cond: Box::new(c),
                        then_expr: Box::new(t),
                        else_expr: Box::new(e),
                    },
                    ty: res_ty,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                }
            }
            ExprKind::Comma { lhs, rhs } => {
                let l = self.check_expr(lhs);
                let r = self.check_expr_rvalue(rhs);
                let ty = r.ty;
                TypedExpr {
                    kind: TypedExprKind::Comma {
                        lhs: Box::new(l),
                        rhs: Box::new(r),
                    },
                    ty,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                }
            }
            ExprKind::Call { callee, args } => {
                if let ExprKind::Ident(name) = &callee.kind {
                    if let Some(intr) = lookup_intrinsic(name) {
                        return self.check_intrinsic(intr, name, args, sp);
                    }
                }
                let ce = self.check_expr_rvalue(callee);
                let func_ty = match self.types.kind(ce.ty).clone() {
                    TypeKind::Pointer { pointee, .. } => pointee,
                    TypeKind::Func { .. } => ce.ty,
                    _ => {
                        self.diags
                            .error(sp, "called object is not a function or function pointer");
                        return TypedExpr {
                            kind: TypedExprKind::ConstInt(0),
                            ty: self.types.ty_i16,
                            is_lvalue: false,
                            is_volatile: false,
                            span: sp,
                        };
                    }
                };
                let (ret_ty, params, variadic, unspec) = match self.types.kind(func_ty).clone() {
                    TypeKind::Func {
                        ret,
                        params,
                        variadic,
                        unspecified_params,
                    } => (ret, params, variadic, unspecified_params),
                    _ => {
                        self.diags.error(sp, "called object is not a function");
                        return TypedExpr {
                            kind: TypedExprKind::ConstInt(0),
                            ty: self.types.ty_i16,
                            is_lvalue: false,
                            is_volatile: false,
                            span: sp,
                        };
                    }
                };

                if !unspec {
                    if !variadic && args.len() != params.len() {
                        self.diags.error(
                            sp,
                            format!(
                                "function call argument count mismatch: expected {}, got {}",
                                params.len(),
                                args.len()
                            ),
                        );
                    } else if variadic && args.len() < params.len() {
                        self.diags.error(
                            sp,
                            format!(
                                "too few arguments to variadic function: expected at least {}, got {}",
                                params.len(),
                                args.len()
                            ),
                        );
                    }
                }

                let mut targs = Vec::with_capacity(args.len());
                for (idx, a) in args.iter().enumerate() {
                    let ta = self.check_expr_rvalue(a);
                    if idx < params.len() {
                        targs.push(self.convert_for_assign(ta, params[idx], a.span));
                    } else {
                        // C default argument promotions for variadic / unspecified params
                        let pty = if self.types.is_integer(ta.ty) {
                            self.types.integer_promote(ta.ty)
                        } else {
                            ta.ty
                        };
                        targs.push(self.cast_to(ta, pty));
                    }
                }
                let fixed_count = if unspec { targs.len() } else { params.len() };
                TypedExpr {
                    kind: TypedExprKind::Call {
                        callee: Box::new(ce),
                        args: targs,
                        fixed_count,
                        variadic,
                    },
                    ty: ret_ty,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                }
            }
        }
    }

    fn inc_step(&self, ty: TypeId) -> u16 {
        if let Some(p) = self.types.pointee(ty) {
            self.types.size_of(p).max(1)
        } else {
            1
        }
    }

    fn check_member_access(
        &mut self,
        base: TypedExpr,
        field: &str,
        is_deref: bool,
        sp: Span,
    ) -> TypedExpr {
        let agg_ty = if is_deref {
            match self.types.pointee(base.ty) {
                Some(p) => p,
                None => {
                    self.diags.error(sp, "member access '->' requires pointer to struct/union");
                    return TypedExpr {
                        kind: TypedExprKind::ConstInt(0),
                        ty: self.types.ty_i16,
                        is_lvalue: false,
                        is_volatile: false,
                        span: sp,
                    };
                }
            }
        } else {
            base.ty
        };

        let sid = match *self.types.kind(agg_ty) {
            TypeKind::Struct(id) | TypeKind::Union(id) => id,
            _ => {
                self.diags
                    .error(sp, "member access on non-struct/union type");
                return TypedExpr {
                    kind: TypedExprKind::ConstInt(0),
                    ty: self.types.ty_i16,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                };
            }
        };

        let Some(fl) = self.types.find_field(sid, field) else {
            self.diags
                .error(sp, format!("no field named '{}' in struct/union", field));
            return TypedExpr {
                kind: TypedExprKind::ConstInt(0),
                ty: self.types.ty_i16,
                is_lvalue: false,
                is_volatile: false,
                span: sp,
            };
        };

        let is_vol = self.types.quals(agg_ty).is_volatile || self.types.quals(fl.ty).is_volatile;
        let is_lv = (is_deref || base.is_lvalue) && !self.types.is_array(fl.ty);
        TypedExpr {
            kind: TypedExprKind::Member {
                base: Box::new(base),
                byte_offset: fl.byte_offset,
                bitfield: fl.bitfield,
                is_deref,
            },
            ty: fl.ty,
            is_lvalue: is_lv,
            is_volatile: is_vol,
            span: sp,
        }
    }

    fn promote_expr_for_arith(&mut self, te: TypedExpr) -> TypedExpr {
        if let TypedExprKind::Member {
            bitfield: Some(bf), ..
        } = te.kind
        {
            let target = self.types.bitfield_promote(&bf);
            return self.cast_to(te, target);
        }
        if self.types.is_integer(te.ty) {
            let target = self.types.integer_promote(te.ty);
            self.cast_to(te, target)
        } else {
            te
        }
    }

    fn check_binary(&mut self, op: BinaryOp, lhs: &Expr, rhs: &Expr, sp: Span) -> TypedExpr {
        if matches!(op, BinaryOp::LogAnd | BinaryOp::LogOr) {
            let l = self.check_cond_expr(lhs);
            let r = self.check_cond_expr(rhs);
            return TypedExpr {
                kind: TypedExprKind::Binary {
                    op,
                    lhs: Box::new(l),
                    rhs: Box::new(r),
                },
                ty: self.types.ty_i16,
                is_lvalue: false,
                is_volatile: false,
                span: sp,
            };
        }

        let l = self.check_expr_rvalue(lhs);
        let r = self.check_expr_rvalue(rhs);

        // Pointer arithmetic: ptr + int, int + ptr, ptr - int, ptr - ptr
        if op == BinaryOp::Add {
            if self.types.is_pointer(l.ty) && self.types.is_integer(r.ty) {
                let elem = self.types.pointee(l.ty).unwrap();
                let elem_size = self.types.size_of(elem).max(1);
                let r = self.promote_expr_for_arith(r);
                let ty = l.ty;
                return TypedExpr {
                    kind: TypedExprKind::PtrArith {
                        op,
                        lhs: Box::new(l),
                        rhs: Box::new(r),
                        elem_size,
                    },
                    ty,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                };
            }
            if self.types.is_integer(l.ty) && self.types.is_pointer(r.ty) {
                let elem = self.types.pointee(r.ty).unwrap();
                let elem_size = self.types.size_of(elem).max(1);
                let l = self.promote_expr_for_arith(l);
                let ty = r.ty;
                return TypedExpr {
                    kind: TypedExprKind::PtrArith {
                        op,
                        lhs: Box::new(r),
                        rhs: Box::new(l),
                        elem_size,
                    },
                    ty,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                };
            }
        }
        if op == BinaryOp::Sub {
            if self.types.is_pointer(l.ty) && self.types.is_integer(r.ty) {
                let elem = self.types.pointee(l.ty).unwrap();
                let elem_size = self.types.size_of(elem).max(1);
                let r = self.promote_expr_for_arith(r);
                let ty = l.ty;
                return TypedExpr {
                    kind: TypedExprKind::PtrArith {
                        op,
                        lhs: Box::new(l),
                        rhs: Box::new(r),
                        elem_size,
                    },
                    ty,
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                };
            }
            if self.types.is_pointer(l.ty) && self.types.is_pointer(r.ty) {
                let elem = self.types.pointee(l.ty).unwrap();
                let elem_size = self.types.size_of(elem).max(1);
                return TypedExpr {
                    kind: TypedExprKind::PtrArith {
                        op,
                        lhs: Box::new(l),
                        rhs: Box::new(r),
                        elem_size,
                    },
                    ty: self.types.ty_i16, // ptrdiff_t = int16_t
                    is_lvalue: false,
                    is_volatile: false,
                    span: sp,
                };
            }
        }

        // Comparisons (including pointer comparisons)
        if matches!(
            op,
            BinaryOp::Eq | BinaryOp::Ne | BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge
        ) {
            let common = if self.types.is_pointer(l.ty) || self.types.is_pointer(r.ty) {
                self.types.ty_u16
            } else {
                let lp = self.promote_expr_for_arith(l.clone());
                let rp = self.promote_expr_for_arith(r.clone());
                self.types.usual_arith_conv(lp.ty, rp.ty)
            };
            let l = self.cast_to(l, common);
            let r = self.cast_to(r, common);
            return TypedExpr {
                kind: TypedExprKind::Binary {
                    op,
                    lhs: Box::new(l),
                    rhs: Box::new(r),
                },
                ty: self.types.ty_i16,
                is_lvalue: false,
                is_volatile: false,
                span: sp,
            };
        }

        // Shifts: promote each operand independently; result has type of promoted LHS
        if matches!(op, BinaryOp::Shl | BinaryOp::Shr) {
            let l = self.promote_expr_for_arith(l);
            let r = self.promote_expr_for_arith(r);
            let ty = l.ty;
            return TypedExpr {
                kind: TypedExprKind::Binary {
                    op,
                    lhs: Box::new(l),
                    rhs: Box::new(r),
                },
                ty,
                is_lvalue: false,
                is_volatile: false,
                span: sp,
            };
        }

        // Standard integer arithmetic/bitwise
        let l = self.promote_expr_for_arith(l);
        let r = self.promote_expr_for_arith(r);
        let common = self.types.usual_arith_conv(l.ty, r.ty);
        let l = self.cast_to(l, common);
        let r = self.cast_to(r, common);
        TypedExpr {
            kind: TypedExprKind::Binary {
                op,
                lhs: Box::new(l),
                rhs: Box::new(r),
            },
            ty: common,
            is_lvalue: false,
            is_volatile: false,
            span: sp,
        }
    }

    fn check_assign(&mut self, op: AssignOp, lhs: &Expr, rhs: &Expr, sp: Span) -> TypedExpr {
        let l = self.check_expr(lhs);
        if !l.is_lvalue {
            self.diags.error(lhs.span, "left-hand side of assignment is not an lvalue");
        }
        let r = self.check_expr_rvalue(rhs);
        let lty = l.ty;

        if op == AssignOp::Assign {
            let r = self.convert_for_assign(r, lty, sp);
            return TypedExpr {
                kind: TypedExprKind::Assign {
                    op,
                    lhs: Box::new(l),
                    rhs: Box::new(r),
                    op_ty: lty,
                    ptr_elem_size: 0,
                },
                ty: lty,
                is_lvalue: false,
                is_volatile: false,
                span: sp,
            };
        }

        if matches!(op, AssignOp::AddAssign | AssignOp::SubAssign) && self.types.is_pointer(lty) {
            let elem = self.types.pointee(lty).unwrap();
            let esz = self.types.size_of(elem).max(1);
            let r = self.promote_expr_for_arith(r);
            return TypedExpr {
                kind: TypedExprKind::Assign {
                    op,
                    lhs: Box::new(l),
                    rhs: Box::new(r),
                    op_ty: lty,
                    ptr_elem_size: esz,
                },
                ty: lty,
                is_lvalue: false,
                is_volatile: false,
                span: sp,
            };
        }

        let r = self.promote_expr_for_arith(r);
        let l_prom = self.types.integer_promote(lty);
        let op_ty = if matches!(op, AssignOp::ShlAssign | AssignOp::ShrAssign) {
            l_prom
        } else {
            self.types.usual_arith_conv(l_prom, r.ty)
        };
        let r = self.cast_to(r, op_ty);
        TypedExpr {
            kind: TypedExprKind::Assign {
                op,
                lhs: Box::new(l),
                rhs: Box::new(r),
                op_ty,
                ptr_elem_size: 0,
            },
            ty: lty,
            is_lvalue: false,
            is_volatile: false,
            span: sp,
        }
    }

    fn get_intrinsic_imm(&mut self, args: &[Expr], idx: usize, max: u16, name: &str) -> u16 {
        let Some(e) = args.get(idx) else {
            return 0;
        };
        match self.eval_ice(e) {
            Some(v) if v >= 0 && v <= max as i32 => v as u16,
            Some(v) => {
                self.diags.error(
                    e.span,
                    format!("constant argument {} to '{}' out of range (0..={})", v, name, max),
                );
                0
            }
            None => {
                self.diags.error(
                    e.span,
                    format!("argument {} to '{}' must be a compile-time constant", idx + 1, name),
                );
                0
            }
        }
    }

    fn try_intrinsic_imm(&mut self, args: &[Expr], idx: usize, max: u16, name: &str) -> Option<u16> {
        let Some(e) = args.get(idx) else {
            return Some(0);
        };
        match self.eval_ice(e) {
            Some(v) if v >= 0 && v <= max as i32 => Some(v as u16),
            Some(v) => {
                self.diags.error(
                    e.span,
                    format!("constant argument {} to '{}' out of range (0..={})", v, name, max),
                );
                Some(0)
            }
            None => None,
        }
    }

    fn const_typed_expr(&self, val: u16, ty: TypeId, span: Span) -> TypedExpr {
        TypedExpr {
            kind: TypedExprKind::ConstInt(val),
            ty,
            is_lvalue: false,
            is_volatile: false,
            span,
        }
    }

    fn check_intrinsic_arg(&mut self, args: &[Expr], idx: usize, imm: Option<u16>, target_ty: TypeId, sp: Span) -> TypedExpr {
        if let Some(v) = imm {
            let v_norm = if target_ty == self.types.ty_bool {
                if v != 0 { 1 } else { 0 }
            } else {
                v
            };
            self.const_typed_expr(v_norm, target_ty, args.get(idx).map(|e| e.span).unwrap_or(sp))
        } else if let Some(e) = args.get(idx) {
            let t = self.check_expr_rvalue(e);
            self.cast_to(t, target_ty)
        } else {
            self.const_typed_expr(0, target_ty, sp)
        }
    }

    fn check_intrinsic(
        &mut self,
        kind: C16Intrinsic,
        name: &str,
        args: &[Expr],
        sp: Span,
    ) -> TypedExpr {
        let expect_count = |diags: &mut DiagBag, want: usize| {
            if args.len() != want {
                diags.error(
                    sp,
                    format!("intrinsic '{}' expects {} argument(s), got {}", name, want, args.len()),
                );
            }
        };

        let (ret_ty, targs, imms) = match kind {
            C16Intrinsic::Nop
            | C16Intrinsic::Cls
            | C16Intrinsic::Vblnk
            | C16Intrinsic::Snd0
            | C16Intrinsic::Snd0c => {
                expect_count(self.diags, 0);
                (self.types.ty_void, Vec::new(), Vec::new())
            }
            C16Intrinsic::StackPtr => {
                expect_count(self.diags, 0);
                (self.types.ty_u16, Vec::new(), Vec::new())
            }
            C16Intrinsic::Bgc => {
                expect_count(self.diags, 1);
                if let Some(c) = self.try_intrinsic_imm(args, 0, 15, name) {
                    (self.types.ty_void, Vec::new(), vec![c])
                } else {
                    let c = self.check_intrinsic_arg(args, 0, None, self.types.ty_u16, sp);
                    (self.types.ty_void, vec![c], Vec::new())
                }
            }
            C16Intrinsic::Spr => {
                expect_count(self.diags, 2);
                let w_imm = self.try_intrinsic_imm(args, 0, 255, name);
                let h_imm = self.try_intrinsic_imm(args, 1, 255, name);
                if let (Some(w), Some(h)) = (w_imm, h_imm) {
                    (self.types.ty_void, Vec::new(), vec![(h << 8) | w])
                } else {
                    let w = self.check_intrinsic_arg(args, 0, w_imm, self.types.ty_u16, sp);
                    let h = self.check_intrinsic_arg(args, 1, h_imm, self.types.ty_u16, sp);
                    (self.types.ty_void, vec![w, h], Vec::new())
                }
            }
            C16Intrinsic::Flip => {
                expect_count(self.diags, 2);
                let h_imm = self.try_intrinsic_imm(args, 0, 1, name);
                let v_imm = self.try_intrinsic_imm(args, 1, 1, name);
                if let (Some(h), Some(v)) = (h_imm, v_imm) {
                    (self.types.ty_void, Vec::new(), vec![h, v])
                } else {
                    let h = self.check_intrinsic_arg(args, 0, h_imm, self.types.ty_bool, sp);
                    let v = self.check_intrinsic_arg(args, 1, v_imm, self.types.ty_bool, sp);
                    (self.types.ty_void, vec![h, v], Vec::new())
                }
            }
            C16Intrinsic::Rnd => {
                expect_count(self.diags, 1);
                if let Some(m) = self.try_intrinsic_imm(args, 0, u16::MAX, name) {
                    (self.types.ty_u16, Vec::new(), vec![m])
                } else {
                    let m = self.check_intrinsic_arg(args, 0, None, self.types.ty_u16, sp);
                    (self.types.ty_u16, vec![m], Vec::new())
                }
            }
            C16Intrinsic::Snd1 | C16Intrinsic::Snd2 | C16Intrinsic::Snd3 => {
                expect_count(self.diags, 1);
                let ms = self.get_intrinsic_imm(args, 0, u16::MAX, name);
                (self.types.ty_void, Vec::new(), vec![ms])
            }
            C16Intrinsic::Sng => {
                expect_count(self.diags, 2);
                let ad_imm = self.try_intrinsic_imm(args, 0, 255, name);
                let vtsr_imm = self.try_intrinsic_imm(args, 1, u16::MAX, name);
                if let (Some(ad), Some(vtsr)) = (ad_imm, vtsr_imm) {
                    (self.types.ty_void, Vec::new(), vec![ad, vtsr])
                } else {
                    let ad = self.check_intrinsic_arg(args, 0, ad_imm, self.types.ty_u16, sp);
                    let vtsr = self.check_intrinsic_arg(args, 1, vtsr_imm, self.types.ty_u16, sp);
                    (self.types.ty_void, vec![ad, vtsr], Vec::new())
                }
            }
            C16Intrinsic::Snc => {
                expect_count(self.diags, 1);
                if let Some(ch) = self.try_intrinsic_imm(args, 0, 3, name) {
                    (self.types.ty_void, Vec::new(), vec![ch])
                } else {
                    let ch = self.check_intrinsic_arg(args, 0, None, self.types.ty_u16, sp);
                    (self.types.ty_void, vec![ch], Vec::new())
                }
            }
            C16Intrinsic::Snp => {
                expect_count(self.diags, 2);
                let freq = self.check_intrinsic_arg(args, 0, None, self.types.ty_u16, sp);
                if let Some(ms) = self.try_intrinsic_imm(args, 1, u16::MAX, name) {
                    (self.types.ty_void, vec![freq], vec![ms])
                } else {
                    let ms = self.check_intrinsic_arg(args, 1, None, self.types.ty_u16, sp);
                    (self.types.ty_void, vec![freq, ms], Vec::new())
                }
            }
            C16Intrinsic::Pal => {
                expect_count(self.diags, 1);
                let ptr = self.check_intrinsic_arg(args, 0, None, self.types.ty_void_ptr, sp);
                (self.types.ty_void, vec![ptr], Vec::new())
            }
            C16Intrinsic::Drw => {
                expect_count(self.diags, 3);
                let mut v = Vec::new();
                if args.len() >= 3 {
                    let x = self.check_expr_rvalue(&args[0]);
                    let y = self.check_expr_rvalue(&args[1]);
                    let p = self.check_expr_rvalue(&args[2]);
                    v.push(self.cast_to(x, self.types.ty_i16));
                    v.push(self.cast_to(y, self.types.ty_i16));
                    v.push(self.cast_to(p, self.types.ty_void_ptr));
                }
                (self.types.ty_bool, v, Vec::new())
            }
            C16Intrinsic::Rect => {
                expect_count(self.diags, 3);
                let mut v = Vec::new();
                if args.len() >= 3 {
                    let x = self.check_expr_rvalue(&args[0]);
                    let y = self.check_expr_rvalue(&args[1]);
                    let c = self.check_expr_rvalue(&args[2]);
                    v.push(self.cast_to(x, self.types.ty_i16));
                    v.push(self.cast_to(y, self.types.ty_i16));
                    v.push(self.cast_to(c, self.types.ty_u16));
                }
                (self.types.ty_bool, v, Vec::new())
            }
        };

        TypedExpr {
            kind: TypedExprKind::Intrinsic {
                kind,
                args: targs,
                imms,
            },
            ty: ret_ty,
            is_lvalue: false,
            is_volatile: false,
            span: sp,
        }
    }
}

fn lookup_intrinsic(name: &str) -> Option<C16Intrinsic> {
    Some(match name {
        "__c16_nop" => C16Intrinsic::Nop,
        "__c16_cls" => C16Intrinsic::Cls,
        "__c16_vblnk" => C16Intrinsic::Vblnk,
        "__c16_bgc" => C16Intrinsic::Bgc,
        "__c16_spr" => C16Intrinsic::Spr,
        "__c16_drw" => C16Intrinsic::Drw,
        "__c16_rect" => C16Intrinsic::Rect,
        "__c16_flip" => C16Intrinsic::Flip,
        "__c16_rnd" => C16Intrinsic::Rnd,
        "__c16_pal" => C16Intrinsic::Pal,
        "__c16_snd0" => C16Intrinsic::Snd0,
        "__c16_snd0c" => C16Intrinsic::Snd0c,
        "__c16_snd1" => C16Intrinsic::Snd1,
        "__c16_snd2" => C16Intrinsic::Snd2,
        "__c16_snd3" => C16Intrinsic::Snd3,
        "__c16_snp" => C16Intrinsic::Snp,
        "__c16_sng" => C16Intrinsic::Sng,
        "__c16_snc" => C16Intrinsic::Snc,
        "__c16_stack_ptr" => C16Intrinsic::StackPtr,
        _ => return None,
    })
}
