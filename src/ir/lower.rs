use std::collections::HashMap;

use crate::frontend::ast::{AssignOp, BinaryOp, UnaryOp};
use crate::frontend::sema::*;
use crate::frontend::types::*;
use crate::ir::*;

pub fn lower_unit(unit: &TypedUnit) -> IrModule {
    let globals = unit
        .globals
        .iter()
        .map(|g| IrGlobal {
            asm_name: g.asm_name.clone(),
            linkage: g.linkage,
            init: g.init.clone(),
        })
        .collect();

    let strings = unit
        .strings
        .iter()
        .enumerate()
        .map(|(i, b)| (format!(".Lstr_{}", i), b.clone()))
        .collect();

    let funcs = unit
        .funcs
        .iter()
        .map(|f| lower_func(unit, f))
        .collect();

    IrModule {
        globals,
        strings,
        funcs,
    }
}

fn lower_type(types: &TypeArena, ty: TypeId) -> IrType {
    match *types.kind(ty) {
        TypeKind::Void => IrType::Void,
        TypeKind::Bool => IrType::U8,
        TypeKind::Int { bits: 8, signed: true } => IrType::I8,
        TypeKind::Int { bits: 8, signed: false } => IrType::U8,
        TypeKind::Int { signed: true, .. } => IrType::I16,
        TypeKind::Int { signed: false, .. } => IrType::U16,
        TypeKind::Enum(eid) => {
            if types.enum_def(eid).is_unsigned {
                IrType::U16
            } else {
                IrType::I16
            }
        }
        TypeKind::Pointer { .. } | TypeKind::Array { .. } | TypeKind::Func { .. } => IrType::Ptr,
        TypeKind::Struct(_) | TypeKind::Union(_) => match types.size_of(ty) {
            0 => IrType::Void,
            1 => IrType::U8,
            2 => IrType::U16,
            _ => IrType::Ptr, // large aggregates manipulated by address
        },
    }
}

fn is_large_agg(types: &TypeArena, ty: TypeId) -> bool {
    types.is_aggregate(ty) && types.size_of(ty) > 2
}

struct SwitchTarget {
    case_blocks: HashMap<u16, BlockId>,
    default_block: Option<BlockId>,
}

struct FuncLowerer<'a> {
    unit: &'a TypedUnit,
    func: IrFunc,
    cur_bb: BlockId,
    terminated: bool,
    local_allocas: HashMap<SymId, AllocaId>,
    byval_params: HashMap<SymId, ValueId>,
    break_stack: Vec<BlockId>,
    continue_stack: Vec<BlockId>,
    switch_stack: Vec<SwitchTarget>,
    goto_labels: HashMap<String, BlockId>,
    ret_ty: TypeId,
    is_main: bool,
}

fn lower_func(unit: &TypedUnit, tf: &TypedFunc) -> IrFunc {
    let ret_large = is_large_agg(&unit.types, tf.ret_ty);
    let sret_size = if ret_large {
        Some(unit.types.size_of(tf.ret_ty))
    } else {
        None
    };
    let ret_ir_ty = if ret_large {
        IrType::Ptr // ABI returns sret pointer in R0
    } else {
        lower_type(&unit.types, tf.ret_ty)
    };

    let mut ir_func = IrFunc {
        name: tf.asm_name.clone(),
        ret_ty: ret_ir_ty,
        sret_size,
        sret_param: None,
        params: Vec::new(),
        is_variadic: tf.variadic,
        linkage: tf.linkage,
        is_inline: tf.is_inline,
        allocas: Vec::new(),
        blocks: Vec::new(),
        value_types: Vec::new(),
    };

    let entry_bb = ir_func.new_block();
    let body_bb = ir_func.new_block();

    if ret_large {
        ir_func.sret_param = Some(ir_func.new_value(IrType::Ptr));
    }

    let mut local_allocas = HashMap::new();
    let mut byval_params = HashMap::new();

    // Create IrParams and entry-block allocas for scalar/small params
    let mut param_stores: Vec<(AllocaId, ValueId, IrType)> = Vec::new();
    for &(psym, pty) in &tf.params {
        if is_large_agg(&unit.types, pty) {
            let sz = unit.types.size_of(pty);
            let pval = ir_func.new_value(IrType::Ptr);
            ir_func.params.push(IrParam {
                val: pval,
                ty: IrType::Ptr,
                byval_size: Some(sz),
            });
            byval_params.insert(psym, pval);
        } else {
            let p_ir_ty = lower_type(&unit.types, pty);
            let pval = ir_func.new_value(p_ir_ty);
            ir_func.params.push(IrParam {
                val: pval,
                ty: p_ir_ty,
                byval_size: None,
            });
            let sz = unit.types.size_of(pty).max(1);
            let al = unit.types.align_of(pty).max(1);
            let scalar_ty = if unit.types.is_scalar(pty) {
                Some(p_ir_ty)
            } else {
                None
            };
            let aid = ir_func.add_alloca(
                sz,
                al,
                scalar_ty,
                unit.symbols[psym.0 as usize].name.clone(),
            );
            local_allocas.insert(psym, aid);
            param_stores.push((aid, pval, p_ir_ty));
        }
    }

    // Allocate entry-block allocas for all locals (including compound literals)
    for loc in &tf.locals {
        let sz = unit.types.size_of(loc.ty).max(1);
        let al = unit.types.align_of(loc.ty).max(1);
        let scalar_ty = if unit.types.is_scalar(loc.ty) && !unit.types.quals(loc.ty).is_volatile {
            Some(lower_type(&unit.types, loc.ty))
        } else {
            None
        };
        let name = unit.symbols[loc.sym.0 as usize].name.clone();
        let aid = ir_func.add_alloca(sz, al, scalar_ty, name);
        local_allocas.insert(loc.sym, aid);
    }

    let mut l = FuncLowerer {
        unit,
        func: ir_func,
        cur_bb: entry_bb,
        terminated: false,
        local_allocas,
        byval_params,
        break_stack: Vec::new(),
        continue_stack: Vec::new(),
        switch_stack: Vec::new(),
        goto_labels: HashMap::new(),
        ret_ty: tf.ret_ty,
        is_main: unit.symbols[tf.sym.0 as usize].name == "main",
    };

    for (aid, pval, pty) in param_stores {
        let ptr = l.emit(IrType::Ptr, InstKind::StackAddr(aid));
        l.emit_void(InstKind::Store {
            ptr,
            val: pval,
            ty: pty,
            volatile: false,
        });
    }
    l.terminate(Terminator::Br(body_bb));
    l.switch_to(body_bb);

    l.lower_stmt(&tf.body);

    if !l.terminated {
        if let Some(sp) = l.func.sret_param {
            l.terminate(Terminator::Ret(Some(sp)));
        } else if l.unit.types.is_void(l.ret_ty) {
            l.terminate(Terminator::Ret(None));
        } else if l.is_main {
            let z = l.emit_const(l.func.ret_ty, 0);
            l.terminate(Terminator::Ret(Some(z)));
        } else {
            let u = l.emit(l.func.ret_ty, InstKind::Undef);
            l.terminate(Terminator::Ret(Some(u)));
        }
    }

    l.func
}

impl<'a> FuncLowerer<'a> {
    fn emit(&mut self, ty: IrType, kind: InstKind) -> ValueId {
        let dst = self.func.new_value(ty);
        self.func.block_mut(self.cur_bb).insts.push(IrInst {
            dst: Some(dst),
            ty,
            kind,
        });
        dst
    }

    fn emit_void(&mut self, kind: InstKind) {
        self.func.block_mut(self.cur_bb).insts.push(IrInst {
            dst: None,
            ty: IrType::Void,
            kind,
        });
    }

    fn emit_const(&mut self, ty: IrType, val: u16) -> ValueId {
        self.emit(ty, InstKind::Const(val))
    }

    fn terminate(&mut self, term: Terminator) {
        if !self.terminated {
            self.func.block_mut(self.cur_bb).term = term;
            self.terminated = true;
        }
    }

    fn switch_to(&mut self, bb: BlockId) {
        self.cur_bb = bb;
        self.terminated = false;
    }

    fn get_or_create_label(&mut self, name: &str) -> BlockId {
        if let Some(&b) = self.goto_labels.get(name) {
            b
        } else {
            let b = self.func.new_block();
            self.goto_labels.insert(name.to_string(), b);
            b
        }
    }

    // ---- Statements ----

    fn lower_stmt(&mut self, stmt: &TypedStmt) {
        if self.terminated {
            // Still lower labeled statements (goto targets / switch cases) that may be reachable!
            match &stmt.kind {
                TypedStmtKind::Label { .. }
                | TypedStmtKind::Case { .. }
                | TypedStmtKind::Default { .. }
                | TypedStmtKind::Block(_) => {}
                _ => return,
            }
        }
        match &stmt.kind {
            TypedStmtKind::Block(stmts) => {
                for s in stmts {
                    self.lower_stmt(s);
                }
            }
            TypedStmtKind::DeclInit { sym, ty, init } => {
                let base_ptr = self.sym_addr(*sym);
                self.lower_local_init(base_ptr, *ty, init);
            }
            TypedStmtKind::Expr(opt) => {
                if let Some(e) = opt {
                    let _ = self.lower_expr(e);
                }
            }
            TypedStmtKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let then_bb = self.func.new_block();
                let else_bb = self.func.new_block();
                let merge_bb = if else_branch.is_some() {
                    self.func.new_block()
                } else {
                    else_bb
                };
                self.lower_branch(cond, then_bb, else_bb);
                self.switch_to(then_bb);
                self.lower_stmt(then_branch);
                self.terminate(Terminator::Br(merge_bb));
                if let Some(eb) = else_branch {
                    self.switch_to(else_bb);
                    self.lower_stmt(eb);
                    self.terminate(Terminator::Br(merge_bb));
                }
                self.switch_to(merge_bb);
            }
            TypedStmtKind::While { cond, body } => {
                let head_bb = self.func.new_block();
                let body_bb = self.func.new_block();
                let exit_bb = self.func.new_block();
                self.terminate(Terminator::Br(head_bb));
                self.switch_to(head_bb);
                self.lower_branch(cond, body_bb, exit_bb);

                self.break_stack.push(exit_bb);
                self.continue_stack.push(head_bb);
                self.switch_to(body_bb);
                self.lower_stmt(body);
                self.terminate(Terminator::Br(head_bb));
                self.break_stack.pop();
                self.continue_stack.pop();

                self.switch_to(exit_bb);
            }
            TypedStmtKind::DoWhile { body, cond } => {
                let body_bb = self.func.new_block();
                let cond_bb = self.func.new_block();
                let exit_bb = self.func.new_block();
                self.terminate(Terminator::Br(body_bb));

                self.break_stack.push(exit_bb);
                self.continue_stack.push(cond_bb);
                self.switch_to(body_bb);
                self.lower_stmt(body);
                self.terminate(Terminator::Br(cond_bb));
                self.break_stack.pop();
                self.continue_stack.pop();

                self.switch_to(cond_bb);
                self.lower_branch(cond, body_bb, exit_bb);
                self.switch_to(exit_bb);
            }
            TypedStmtKind::For {
                init,
                cond,
                step,
                body,
            } => {
                if let Some(i) = init {
                    self.lower_stmt(i);
                }
                let head_bb = self.func.new_block();
                let body_bb = self.func.new_block();
                let step_bb = self.func.new_block();
                let exit_bb = self.func.new_block();
                self.terminate(Terminator::Br(head_bb));

                self.switch_to(head_bb);
                if let Some(c) = cond {
                    self.lower_branch(c, body_bb, exit_bb);
                } else {
                    self.terminate(Terminator::Br(body_bb));
                }

                self.break_stack.push(exit_bb);
                self.continue_stack.push(step_bb);
                self.switch_to(body_bb);
                self.lower_stmt(body);
                self.terminate(Terminator::Br(step_bb));
                self.break_stack.pop();
                self.continue_stack.pop();

                self.switch_to(step_bb);
                if let Some(s) = step {
                    let _ = self.lower_expr(s);
                }
                self.terminate(Terminator::Br(head_bb));
                self.switch_to(exit_bb);
            }
            TypedStmtKind::Switch {
                cond,
                body,
                cases,
                has_default,
                ..
            } => {
                let val = self.lower_expr(cond);
                let exit_bb = self.func.new_block();
                let mut case_blocks = HashMap::new();
                let mut case_list = Vec::with_capacity(cases.len());
                for &c in cases {
                    let b = self.func.new_block();
                    case_blocks.insert(c, b);
                    case_list.push((c, b));
                }
                let default_block = if *has_default {
                    Some(self.func.new_block())
                } else {
                    None
                };
                let default_bb = default_block.unwrap_or(exit_bb);
                self.terminate(Terminator::Switch {
                    val,
                    default_bb,
                    cases: case_list,
                });

                self.break_stack.push(exit_bb);
                self.switch_stack.push(SwitchTarget {
                    case_blocks,
                    default_block,
                });
                let dead_start = self.func.new_block();
                self.switch_to(dead_start);
                self.lower_stmt(body);
                self.terminate(Terminator::Br(exit_bb));
                self.switch_stack.pop();
                self.break_stack.pop();

                self.switch_to(exit_bb);
            }
            TypedStmtKind::Case { value, body } => {
                let target = self
                    .switch_stack
                    .last()
                    .and_then(|s| s.case_blocks.get(value).copied())
                    .unwrap_or_else(|| self.func.new_block());
                if !self.terminated {
                    self.terminate(Terminator::Br(target));
                }
                self.switch_to(target);
                self.lower_stmt(body);
            }
            TypedStmtKind::Default { body } => {
                let target = self
                    .switch_stack
                    .last()
                    .and_then(|s| s.default_block)
                    .unwrap_or_else(|| self.func.new_block());
                if !self.terminated {
                    self.terminate(Terminator::Br(target));
                }
                self.switch_to(target);
                self.lower_stmt(body);
            }
            TypedStmtKind::Label { name, body } => {
                let target = self.get_or_create_label(name);
                if !self.terminated {
                    self.terminate(Terminator::Br(target));
                }
                self.switch_to(target);
                self.lower_stmt(body);
            }
            TypedStmtKind::Goto(name) => {
                let target = self.get_or_create_label(name);
                self.terminate(Terminator::Br(target));
            }
            TypedStmtKind::Break => {
                if let Some(&target) = self.break_stack.last() {
                    self.terminate(Terminator::Br(target));
                }
            }
            TypedStmtKind::Continue => {
                if let Some(&target) = self.continue_stack.last() {
                    self.terminate(Terminator::Br(target));
                }
            }
            TypedStmtKind::Return(opt) => {
                if let Some(sp) = self.func.sret_param {
                    if let Some(e) = opt {
                        let sz = self.func.sret_size.unwrap();
                        let src = self.lower_addr_of_rvalue_agg(e);
                        self.emit_void(InstKind::MemCpy {
                            dst: sp,
                            src,
                            size: sz,
                        });
                    }
                    self.terminate(Terminator::Ret(Some(sp)));
                } else if let Some(e) = opt {
                    let v = self.lower_expr(e);
                    self.terminate(Terminator::Ret(Some(v)));
                } else {
                    self.terminate(Terminator::Ret(None));
                }
            }
            TypedStmtKind::InlineAsm(text) => {
                self.emit_void(InstKind::InlineAsm(text.clone()));
            }
        }
    }

    fn lower_local_init(&mut self, base_ptr: ValueId, ty: TypeId, init: &LocalInit) {
        let total = self.unit.types.size_of(ty);
        if init.zero_first && total > 0 {
            self.emit_void(InstKind::MemSet {
                dst: base_ptr,
                val: 0,
                size: total,
            });
        }
        for st in &init.stores {
            let ptr = self.offset_ptr(base_ptr, st.byte_offset);
            if let Some(bf) = st.bitfield {
                let val = self.lower_expr(&st.expr);
                self.store_bitfield(ptr, bf, val, false);
            } else if is_large_agg(&self.unit.types, st.ty) {
                let src = self.lower_addr_of_rvalue_agg(&st.expr);
                let sz = self.unit.types.size_of(st.ty);
                self.emit_void(InstKind::MemCpy {
                    dst: ptr,
                    src,
                    size: sz,
                });
            } else {
                let val = self.lower_expr(&st.expr);
                let ir_ty = lower_type(&self.unit.types, st.ty);
                self.emit_void(InstKind::Store {
                    ptr,
                    val,
                    ty: ir_ty,
                    volatile: false,
                });
            }
        }
    }

    fn offset_ptr(&mut self, base: ValueId, byte_offset: u16) -> ValueId {
        if byte_offset == 0 {
            return base;
        }
        let off = self.emit_const(IrType::U16, byte_offset);
        self.emit(
            IrType::Ptr,
            InstKind::BinOp {
                op: IrBinOp::Add,
                lhs: base,
                rhs: off,
            },
        )
    }

    // ---- Bitfield helpers ----

    fn load_bitfield(&mut self, unit_ptr: ValueId, bf: BitfieldLayout, volatile: bool) -> ValueId {
        let unit_ir_ty = lower_type(&self.unit.types, bf.unit_ty);
        let raw = self.emit(
            unit_ir_ty,
            InstKind::Load {
                ptr: unit_ptr,
                ty: unit_ir_ty,
                volatile,
            },
        );
        let wide = if unit_ir_ty.is_8bit() {
            self.emit(IrType::U16, InstKind::ZExt { val: raw })
        } else {
            raw
        };
        let extracted = if bf.signed {
            let lshift = 16u16.saturating_sub(bf.bit_offset as u16 + bf.bit_width as u16);
            let rshift = 16u16.saturating_sub(bf.bit_width as u16);
            let shifted_l = if lshift > 0 {
                let c = self.emit_const(IrType::U16, lshift);
                self.emit(
                    IrType::I16,
                    InstKind::BinOp {
                        op: IrBinOp::Shl,
                        lhs: wide,
                        rhs: c,
                    },
                )
            } else {
                wide
            };
            if rshift > 0 {
                let c = self.emit_const(IrType::U16, rshift);
                self.emit(
                    IrType::I16,
                    InstKind::BinOp {
                        op: IrBinOp::AShr,
                        lhs: shifted_l,
                        rhs: c,
                    },
                )
            } else {
                shifted_l
            }
        } else {
            let shifted = if bf.bit_offset > 0 {
                let c = self.emit_const(IrType::U16, bf.bit_offset as u16);
                self.emit(
                    IrType::U16,
                    InstKind::BinOp {
                        op: IrBinOp::LShr,
                        lhs: wide,
                        rhs: c,
                    },
                )
            } else {
                wide
            };
            if bf.bit_width < 16 {
                let mask = (1u16 << bf.bit_width) - 1;
                let mc = self.emit_const(IrType::U16, mask);
                self.emit(
                    IrType::U16,
                    InstKind::BinOp {
                        op: IrBinOp::And,
                        lhs: shifted,
                        rhs: mc,
                    },
                )
            } else {
                shifted
            }
        };
        if unit_ir_ty.is_8bit() {
            self.emit(unit_ir_ty, InstKind::Trunc { val: extracted })
        } else {
            extracted
        }
    }

    fn store_bitfield(
        &mut self,
        unit_ptr: ValueId,
        bf: BitfieldLayout,
        new_val: ValueId,
        volatile: bool,
    ) -> ValueId {
        let unit_ir_ty = lower_type(&self.unit.types, bf.unit_ty);
        let cur = self.emit(
            unit_ir_ty,
            InstKind::Load {
                ptr: unit_ptr,
                ty: unit_ir_ty,
                volatile,
            },
        );
        let cur_w = if unit_ir_ty.is_8bit() {
            self.emit(IrType::U16, InstKind::ZExt { val: cur })
        } else {
            cur
        };
        let val_w = if self.func.val_ty(new_val).is_8bit() {
            self.emit(IrType::U16, InstKind::ZExt { val: new_val })
        } else {
            new_val
        };
        let field_mask: u16 = if bf.bit_width >= 16 {
            0xFFFF
        } else {
            (1u16 << bf.bit_width) - 1
        };
        let mc = self.emit_const(IrType::U16, field_mask);
        let masked_val = self.emit(
            IrType::U16,
            InstKind::BinOp {
                op: IrBinOp::And,
                lhs: val_w,
                rhs: mc,
            },
        );
        let positioned = if bf.bit_offset > 0 {
            let sc = self.emit_const(IrType::U16, bf.bit_offset as u16);
            self.emit(
                IrType::U16,
                InstKind::BinOp {
                    op: IrBinOp::Shl,
                    lhs: masked_val,
                    rhs: sc,
                },
            )
        } else {
            masked_val
        };
        let clear_mask = !(field_mask << bf.bit_offset);
        let cmc = self.emit_const(IrType::U16, clear_mask);
        let cleared = self.emit(
            IrType::U16,
            InstKind::BinOp {
                op: IrBinOp::And,
                lhs: cur_w,
                rhs: cmc,
            },
        );
        let combined = self.emit(
            IrType::U16,
            InstKind::BinOp {
                op: IrBinOp::Or,
                lhs: cleared,
                rhs: positioned,
            },
        );
        let to_store = if unit_ir_ty.is_8bit() {
            self.emit(unit_ir_ty, InstKind::Trunc { val: combined })
        } else {
            combined
        };
        self.emit_void(InstKind::Store {
            ptr: unit_ptr,
            val: to_store,
            ty: unit_ir_ty,
            volatile,
        });
        // Result of bitfield assignment is the truncated/sign-extended stored field value
        if bf.signed && bf.bit_width < 16 {
            let sh = self.emit_const(IrType::U16, 16 - bf.bit_width as u16);
            let l = self.emit(
                IrType::I16,
                InstKind::BinOp {
                    op: IrBinOp::Shl,
                    lhs: masked_val,
                    rhs: sh,
                },
            );
            let r = self.emit(
                IrType::I16,
                InstKind::BinOp {
                    op: IrBinOp::AShr,
                    lhs: l,
                    rhs: sh,
                },
            );
            if unit_ir_ty.is_8bit() {
                self.emit(unit_ir_ty, InstKind::Trunc { val: r })
            } else {
                r
            }
        } else if unit_ir_ty.is_8bit() {
            self.emit(unit_ir_ty, InstKind::Trunc { val: masked_val })
        } else {
            masked_val
        }
    }

    // ---- Addresses & Lvalues ----

    fn sym_addr(&mut self, sym: SymId) -> ValueId {
        if let Some(&aid) = self.local_allocas.get(&sym) {
            return self.emit(IrType::Ptr, InstKind::StackAddr(aid));
        }
        if let Some(&pval) = self.byval_params.get(&sym) {
            return pval;
        }
        let asm = self.unit.symbols[sym.0 as usize].asm_name.clone();
        self.emit(IrType::Ptr, InstKind::GlobalAddr(asm))
    }

    fn lower_lvalue(&mut self, expr: &TypedExpr) -> (ValueId, Option<BitfieldLayout>, bool) {
        match &expr.kind {
            TypedExprKind::Var(sym) => (self.sym_addr(*sym), None, expr.is_volatile),
            TypedExprKind::StringLit(sid) => (
                self.emit(IrType::Ptr, InstKind::GlobalAddr(format!(".Lstr_{}", sid))),
                None,
                false,
            ),
            TypedExprKind::Unary {
                op: UnaryOp::Deref,
                expr: inner,
            } => {
                let p = self.lower_expr(inner);
                (p, None, expr.is_volatile)
            }
            TypedExprKind::Member {
                base,
                byte_offset,
                bitfield,
                is_deref,
            } => {
                let base_ptr = if *is_deref {
                    self.lower_expr(base)
                } else {
                    self.lower_addr_of_rvalue_agg(base)
                };
                let ptr = self.offset_ptr(base_ptr, *byte_offset);
                (ptr, *bitfield, expr.is_volatile)
            }
            TypedExprKind::CompoundLit { sym, init } => {
                let ptr = self.sym_addr(*sym);
                self.lower_local_init(ptr, expr.ty, init);
                (ptr, None, expr.is_volatile)
            }
            _ => {
                // Fallback for non-addressable rvalue aggregate (e.g. function call returning small struct)
                let v = self.lower_expr(expr);
                let sz = self.unit.types.size_of(expr.ty).max(1);
                let aid = self.func.add_alloca(sz, 2, None, "__tmp_agg".to_string());
                let ptr = self.emit(IrType::Ptr, InstKind::StackAddr(aid));
                let ir_ty = lower_type(&self.unit.types, expr.ty);
                if ir_ty != IrType::Void {
                    self.emit_void(InstKind::Store {
                        ptr,
                        val: v,
                        ty: ir_ty,
                        volatile: false,
                    });
                }
                (ptr, None, false)
            }
        }
    }

    fn lower_addr_of_rvalue_agg(&mut self, expr: &TypedExpr) -> ValueId {
        if expr.is_lvalue || self.unit.types.is_array(expr.ty) {
            return self.lower_lvalue(expr).0;
        }
        // Rvalue aggregate (e.g. call returning >2B struct or ternary of structs)
        if is_large_agg(&self.unit.types, expr.ty) {
            return self.lower_expr(expr);
        }
        // Small aggregate (<= 2B) rvalue materialized into a temp alloca
        let v = self.lower_expr(expr);
        let sz = self.unit.types.size_of(expr.ty).max(1);
        let aid = self.func.add_alloca(sz, 2, None, "__tmp_sm".to_string());
        let ptr = self.emit(IrType::Ptr, InstKind::StackAddr(aid));
        let ir_ty = lower_type(&self.unit.types, expr.ty);
        self.emit_void(InstKind::Store {
            ptr,
            val: v,
            ty: ir_ty,
            volatile: false,
        });
        ptr
    }

    // ---- Conditional branching (short-circuiting &&, ||, !) ----

    fn lower_branch(&mut self, cond: &TypedExpr, true_bb: BlockId, false_bb: BlockId) {
        match &cond.kind {
            TypedExprKind::Binary {
                op: BinaryOp::LogAnd,
                lhs,
                rhs,
            } => {
                let rhs_bb = self.func.new_block();
                self.lower_branch(lhs, rhs_bb, false_bb);
                self.switch_to(rhs_bb);
                self.lower_branch(rhs, true_bb, false_bb);
            }
            TypedExprKind::Binary {
                op: BinaryOp::LogOr,
                lhs,
                rhs,
            } => {
                let rhs_bb = self.func.new_block();
                self.lower_branch(lhs, true_bb, rhs_bb);
                self.switch_to(rhs_bb);
                self.lower_branch(rhs, true_bb, false_bb);
            }
            TypedExprKind::Unary {
                op: UnaryOp::LogNot,
                expr: inner,
            } => {
                self.lower_branch(inner, false_bb, true_bb);
            }
            _ => {
                let v = self.lower_expr(cond);
                let cmp = self.as_bool_cond(v);
                self.terminate(Terminator::CondBr {
                    cond: cmp,
                    then_bb: true_bb,
                    else_bb: false_bb,
                });
            }
        }
    }

    fn as_bool_cond(&mut self, v: ValueId) -> ValueId {
        let vty = self.func.val_ty(v);
        let wide = if vty.is_8bit() {
            self.emit(IrType::U16, InstKind::ZExt { val: v })
        } else {
            v
        };
        let z = self.emit_const(IrType::U16, 0);
        self.emit(
            IrType::U8,
            InstKind::ICmp {
                pred: ICmpPred::Ne,
                lhs: wide,
                rhs: z,
            },
        )
    }

    // ---- Expressions ----

    fn lower_expr(&mut self, expr: &TypedExpr) -> ValueId {
        let ir_ty = lower_type(&self.unit.types, expr.ty);
        match &expr.kind {
            TypedExprKind::ConstInt(v) => self.emit_const(ir_ty, *v),
            TypedExprKind::StringLit(sid) => {
                self.emit(IrType::Ptr, InstKind::GlobalAddr(format!(".Lstr_{}", sid)))
            }
            TypedExprKind::Var(sym) => {
                let ty = expr.ty;
                if self.unit.types.is_array(ty)
                    || self.unit.types.is_func(ty)
                    || is_large_agg(&self.unit.types, ty)
                {
                    self.sym_addr(*sym)
                } else {
                    let ptr = self.sym_addr(*sym);
                    self.emit(
                        ir_ty,
                        InstKind::Load {
                            ptr,
                            ty: ir_ty,
                            volatile: expr.is_volatile,
                        },
                    )
                }
            }
            TypedExprKind::CompoundLit { sym, init } => {
                let ptr = self.sym_addr(*sym);
                self.lower_local_init(ptr, expr.ty, init);
                if is_large_agg(&self.unit.types, expr.ty) || self.unit.types.is_array(expr.ty) {
                    ptr
                } else {
                    self.emit(
                        ir_ty,
                        InstKind::Load {
                            ptr,
                            ty: ir_ty,
                            volatile: expr.is_volatile,
                        },
                    )
                }
            }
            TypedExprKind::Cast { expr: inner } => {
                if self.unit.types.is_void(expr.ty) {
                    let _ = self.lower_expr(inner);
                    return self.emit_const(IrType::U16, 0);
                }
                // Array-to-pointer or function-to-pointer decay
                if self.unit.types.is_array(inner.ty) || self.unit.types.is_func(inner.ty) {
                    return self.lower_lvalue(inner).0;
                }
                let val = self.lower_expr(inner);
                self.convert_val(val, inner.ty, expr.ty)
            }
            TypedExprKind::Unary { op, expr: inner } => match op {
                UnaryOp::AddrOf => self.lower_lvalue(inner).0,
                UnaryOp::Deref => {
                    let ptr = self.lower_expr(inner);
                    if is_large_agg(&self.unit.types, expr.ty) || self.unit.types.is_array(expr.ty)
                    {
                        ptr
                    } else {
                        self.emit(
                            ir_ty,
                            InstKind::Load {
                                ptr,
                                ty: ir_ty,
                                volatile: expr.is_volatile,
                            },
                        )
                    }
                }
                UnaryOp::Plus => self.lower_expr(inner),
                UnaryOp::Neg => {
                    let v = self.lower_expr(inner);
                    self.emit(ir_ty, InstKind::UnaryOp { op: IrUnaryOp::Neg, val: v })
                }
                UnaryOp::BitNot => {
                    let v = self.lower_expr(inner);
                    self.emit(ir_ty, InstKind::UnaryOp { op: IrUnaryOp::Not, val: v })
                }
                UnaryOp::LogNot => {
                    let v = self.lower_expr(inner);
                    let w = self.widen_to_16(v, inner.ty);
                    let z = self.emit_const(IrType::U16, 0);
                    let c = self.emit(
                        IrType::U8,
                        InstKind::ICmp {
                            pred: ICmpPred::Eq,
                            lhs: w,
                            rhs: z,
                        },
                    );
                    self.emit(IrType::I16, InstKind::ZExt { val: c })
                }
                UnaryOp::PreInc | UnaryOp::PreDec => unreachable!(),
            },
            TypedExprKind::Member {
                base,
                byte_offset,
                bitfield,
                is_deref,
            } => {
                let base_ptr = if *is_deref {
                    self.lower_expr(base)
                } else {
                    self.lower_addr_of_rvalue_agg(base)
                };
                let ptr = self.offset_ptr(base_ptr, *byte_offset);
                if let Some(bf) = bitfield {
                    self.load_bitfield(ptr, *bf, expr.is_volatile)
                } else if is_large_agg(&self.unit.types, expr.ty)
                    || self.unit.types.is_array(expr.ty)
                {
                    ptr
                } else {
                    self.emit(
                        ir_ty,
                        InstKind::Load {
                            ptr,
                            ty: ir_ty,
                            volatile: expr.is_volatile,
                        },
                    )
                }
            }
            TypedExprKind::PtrArith {
                op,
                lhs,
                rhs,
                elem_size,
            } => {
                let l = self.lower_expr(lhs);
                let r = self.lower_expr(rhs);
                if *op == BinaryOp::Sub
                    && self.unit.types.is_pointer(lhs.ty)
                    && self.unit.types.is_pointer(rhs.ty)
                {
                    let diff = self.emit(
                        IrType::I16,
                        InstKind::BinOp {
                            op: IrBinOp::Sub,
                            lhs: l,
                            rhs: r,
                        },
                    );
                    if *elem_size > 1 {
                        let c = self.emit_const(IrType::I16, *elem_size);
                        self.emit(
                            IrType::I16,
                            InstKind::BinOp {
                                op: IrBinOp::SDiv,
                                lhs: diff,
                                rhs: c,
                            },
                        )
                    } else {
                        diff
                    }
                } else {
                    let scaled = if *elem_size > 1 {
                        let c = self.emit_const(IrType::U16, *elem_size);
                        self.emit(
                            IrType::U16,
                            InstKind::BinOp {
                                op: IrBinOp::Mul,
                                lhs: r,
                                rhs: c,
                            },
                        )
                    } else {
                        r
                    };
                    let bop = if *op == BinaryOp::Add {
                        IrBinOp::Add
                    } else {
                        IrBinOp::Sub
                    };
                    self.emit(
                        IrType::Ptr,
                        InstKind::BinOp {
                            op: bop,
                            lhs: l,
                            rhs: scaled,
                        },
                    )
                }
            }
            TypedExprKind::Binary { op, lhs, rhs } => match op {
                BinaryOp::LogAnd | BinaryOp::LogOr => {
                    let true_bb = self.func.new_block();
                    let false_bb = self.func.new_block();
                    let merge_bb = self.func.new_block();
                    self.lower_branch(expr, true_bb, false_bb);
                    self.switch_to(true_bb);
                    let one = self.emit_const(IrType::I16, 1);
                    self.terminate(Terminator::Br(merge_bb));
                    self.switch_to(false_bb);
                    let zero = self.emit_const(IrType::I16, 0);
                    self.terminate(Terminator::Br(merge_bb));
                    self.switch_to(merge_bb);
                    let dst = self.func.new_value(IrType::I16);
                    self.func.block_mut(merge_bb).phis.push(PhiNode {
                        dst,
                        ty: IrType::I16,
                        incoming: vec![(true_bb, one), (false_bb, zero)],
                    });
                    dst
                }
                BinaryOp::Eq
                | BinaryOp::Ne
                | BinaryOp::Lt
                | BinaryOp::Le
                | BinaryOp::Gt
                | BinaryOp::Ge => {
                    let l = self.lower_expr(lhs);
                    let r = self.lower_expr(rhs);
                    let unsigned = self.unit.types.is_unsigned(lhs.ty);
                    let pred = match (op, unsigned) {
                        (BinaryOp::Eq, _) => ICmpPred::Eq,
                        (BinaryOp::Ne, _) => ICmpPred::Ne,
                        (BinaryOp::Lt, false) => ICmpPred::SLt,
                        (BinaryOp::Le, false) => ICmpPred::SLe,
                        (BinaryOp::Gt, false) => ICmpPred::SGt,
                        (BinaryOp::Ge, false) => ICmpPred::SGe,
                        (BinaryOp::Lt, true) => ICmpPred::ULt,
                        (BinaryOp::Le, true) => ICmpPred::ULe,
                        (BinaryOp::Gt, true) => ICmpPred::UGt,
                        (BinaryOp::Ge, true) => ICmpPred::UGe,
                        _ => unreachable!(),
                    };
                    let c = self.emit(IrType::U8, InstKind::ICmp { pred, lhs: l, rhs: r });
                    self.emit(IrType::I16, InstKind::ZExt { val: c })
                }
                _ => {
                    let l = self.lower_expr(lhs);
                    let r = self.lower_expr(rhs);
                    let unsigned = self.unit.types.is_unsigned(expr.ty);
                    let bop = match (op, unsigned) {
                        (BinaryOp::Add, _) => IrBinOp::Add,
                        (BinaryOp::Sub, _) => IrBinOp::Sub,
                        (BinaryOp::Mul, _) => IrBinOp::Mul,
                        (BinaryOp::Div, false) => IrBinOp::SDiv,
                        (BinaryOp::Div, true) => IrBinOp::UDiv,
                        (BinaryOp::Mod, false) => IrBinOp::SRem,
                        (BinaryOp::Mod, true) => IrBinOp::URem,
                        (BinaryOp::BitAnd, _) => IrBinOp::And,
                        (BinaryOp::BitOr, _) => IrBinOp::Or,
                        (BinaryOp::BitXor, _) => IrBinOp::Xor,
                        (BinaryOp::Shl, _) => IrBinOp::Shl,
                        (BinaryOp::Shr, false) => IrBinOp::AShr,
                        (BinaryOp::Shr, true) => IrBinOp::LShr,
                        _ => unreachable!(),
                    };
                    self.emit(ir_ty, InstKind::BinOp { op: bop, lhs: l, rhs: r })
                }
            },
            TypedExprKind::Assign {
                op,
                lhs,
                rhs,
                op_ty,
                ptr_elem_size,
            } => {
                let (ptr, bf, volatile) = self.lower_lvalue(lhs);
                if *op == AssignOp::Assign {
                    if let Some(bf) = bf {
                        let rval = self.lower_expr(rhs);
                        return self.store_bitfield(ptr, bf, rval, volatile);
                    }
                    if is_large_agg(&self.unit.types, lhs.ty) {
                        let src = self.lower_addr_of_rvalue_agg(rhs);
                        let sz = self.unit.types.size_of(lhs.ty);
                        self.emit_void(InstKind::MemCpy {
                            dst: ptr,
                            src,
                            size: sz,
                        });
                        return ptr;
                    }
                    let rval = self.lower_expr(rhs);
                    self.emit_void(InstKind::Store {
                        ptr,
                        val: rval,
                        ty: ir_ty,
                        volatile,
                    });
                    return rval;
                }

                // Compound assignment: evaluate LHS address once, load, compute, store!
                let cur = if let Some(bf) = bf {
                    self.load_bitfield(ptr, bf, volatile)
                } else {
                    self.emit(
                        ir_ty,
                        InstKind::Load {
                            ptr,
                            ty: ir_ty,
                            volatile,
                        },
                    )
                };
                let rval = self.lower_expr(rhs);
                let next_val = if *ptr_elem_size > 0 {
                    let scaled = if *ptr_elem_size > 1 {
                        let c = self.emit_const(IrType::U16, *ptr_elem_size);
                        self.emit(
                            IrType::U16,
                            InstKind::BinOp {
                                op: IrBinOp::Mul,
                                lhs: rval,
                                rhs: c,
                            },
                        )
                    } else {
                        rval
                    };
                    let bop = if *op == AssignOp::AddAssign {
                        IrBinOp::Add
                    } else {
                        IrBinOp::Sub
                    };
                    self.emit(
                        IrType::Ptr,
                        InstKind::BinOp {
                            op: bop,
                            lhs: cur,
                            rhs: scaled,
                        },
                    )
                } else {
                    let cur_op = self.convert_val(cur, lhs.ty, *op_ty);
                    let op_ir_ty = lower_type(&self.unit.types, *op_ty);
                    let unsigned = self.unit.types.is_unsigned(*op_ty);
                    let bop = match (op, unsigned) {
                        (AssignOp::AddAssign, _) => IrBinOp::Add,
                        (AssignOp::SubAssign, _) => IrBinOp::Sub,
                        (AssignOp::MulAssign, _) => IrBinOp::Mul,
                        (AssignOp::DivAssign, false) => IrBinOp::SDiv,
                        (AssignOp::DivAssign, true) => IrBinOp::UDiv,
                        (AssignOp::ModAssign, false) => IrBinOp::SRem,
                        (AssignOp::ModAssign, true) => IrBinOp::URem,
                        (AssignOp::ShlAssign, _) => IrBinOp::Shl,
                        (AssignOp::ShrAssign, false) => IrBinOp::AShr,
                        (AssignOp::ShrAssign, true) => IrBinOp::LShr,
                        (AssignOp::AndAssign, _) => IrBinOp::And,
                        (AssignOp::XorAssign, _) => IrBinOp::Xor,
                        (AssignOp::OrAssign, _) => IrBinOp::Or,
                        (AssignOp::Assign, _) => unreachable!(),
                    };
                    let res = self.emit(
                        op_ir_ty,
                        InstKind::BinOp {
                            op: bop,
                            lhs: cur_op,
                            rhs: rval,
                        },
                    );
                    self.convert_val(res, *op_ty, lhs.ty)
                };

                if let Some(bf) = bf {
                    self.store_bitfield(ptr, bf, next_val, volatile)
                } else {
                    self.emit_void(InstKind::Store {
                        ptr,
                        val: next_val,
                        ty: ir_ty,
                        volatile,
                    });
                    next_val
                }
            }
            TypedExprKind::PreIncDec { is_inc, expr: inner, step }
            | TypedExprKind::PostIncDec { is_inc, expr: inner, step } => {
                let is_pre = matches!(expr.kind, TypedExprKind::PreIncDec { .. });
                let (ptr, bf, volatile) = self.lower_lvalue(inner);
                let old = if let Some(bf) = bf {
                    self.load_bitfield(ptr, bf, volatile)
                } else {
                    self.emit(
                        ir_ty,
                        InstKind::Load {
                            ptr,
                            ty: ir_ty,
                            volatile,
                        },
                    )
                };
                let old_w = self.widen_to_16(old, inner.ty);
                let c = self.emit_const(IrType::U16, *step);
                let bop = if *is_inc { IrBinOp::Add } else { IrBinOp::Sub };
                let next_w = self.emit(
                    if ir_ty.is_8bit() { IrType::U16 } else { ir_ty },
                    InstKind::BinOp {
                        op: bop,
                        lhs: old_w,
                        rhs: c,
                    },
                );
                let next = if self.unit.types.is_bool(inner.ty) {
                    self.emit(IrType::U8, InstKind::BoolNorm { val: next_w })
                } else if ir_ty.is_8bit() {
                    self.emit(ir_ty, InstKind::Trunc { val: next_w })
                } else {
                    next_w
                };
                let stored = if let Some(bf) = bf {
                    self.store_bitfield(ptr, bf, next, volatile)
                } else {
                    self.emit_void(InstKind::Store {
                        ptr,
                        val: next,
                        ty: ir_ty,
                        volatile,
                    });
                    next
                };
                if is_pre { stored } else { old }
            }
            TypedExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                let then_bb = self.func.new_block();
                let else_bb = self.func.new_block();
                let merge_bb = self.func.new_block();
                self.lower_branch(cond, then_bb, else_bb);

                self.switch_to(then_bb);
                let tv = self.lower_expr(then_expr);
                let then_end = self.cur_bb;
                self.terminate(Terminator::Br(merge_bb));

                self.switch_to(else_bb);
                let ev = self.lower_expr(else_expr);
                let else_end = self.cur_bb;
                self.terminate(Terminator::Br(merge_bb));

                self.switch_to(merge_bb);
                if ir_ty == IrType::Void {
                    self.emit_const(IrType::U16, 0)
                } else {
                    let dst = self.func.new_value(ir_ty);
                    self.func.block_mut(merge_bb).phis.push(PhiNode {
                        dst,
                        ty: ir_ty,
                        incoming: vec![(then_end, tv), (else_end, ev)],
                    });
                    dst
                }
            }
            TypedExprKind::Comma { lhs, rhs } => {
                let _ = self.lower_expr(lhs);
                self.lower_expr(rhs)
            }
            TypedExprKind::Call {
                callee,
                args,
                fixed_count,
                variadic,
            } => {
                // Detect direct call to named function symbol
                let target = self.resolve_call_target(callee);
                let mut call_args = Vec::with_capacity(args.len());
                for a in args {
                    if is_large_agg(&self.unit.types, a.ty) {
                        let ptr = self.lower_addr_of_rvalue_agg(a);
                        call_args.push(CallArg::ByVal {
                            ptr,
                            size: self.unit.types.size_of(a.ty),
                        });
                    } else {
                        let v = self.lower_expr(a);
                        call_args.push(CallArg::Scalar(v));
                    }
                }
                if is_large_agg(&self.unit.types, expr.ty) {
                    let sz = self.unit.types.size_of(expr.ty);
                    let al = self.unit.types.align_of(expr.ty).max(2);
                    let aid = self.func.add_alloca(sz, al, None, "__sret_tmp".to_string());
                    let sret_ptr = self.emit(IrType::Ptr, InstKind::StackAddr(aid));
                    self.emit_void(InstKind::Call {
                        callee: target,
                        args: call_args,
                        fixed_count: *fixed_count,
                        variadic: *variadic,
                        sret: Some((sret_ptr, sz)),
                    });
                    sret_ptr
                } else if ir_ty == IrType::Void {
                    self.emit_void(InstKind::Call {
                        callee: target,
                        args: call_args,
                        fixed_count: *fixed_count,
                        variadic: *variadic,
                        sret: None,
                    });
                    self.emit_const(IrType::U16, 0)
                } else {
                    self.emit(
                        ir_ty,
                        InstKind::Call {
                            callee: target,
                            args: call_args,
                            fixed_count: *fixed_count,
                            variadic: *variadic,
                            sret: None,
                        },
                    )
                }
            }
            TypedExprKind::VaStart { ap } => {
                let (ptr, _, volatile) = self.lower_lvalue(ap);
                let va = self.emit(IrType::Ptr, InstKind::VaStart);
                self.emit_void(InstKind::Store {
                    ptr,
                    val: va,
                    ty: IrType::Ptr,
                    volatile,
                });
                self.emit_const(IrType::U16, 0)
            }
            TypedExprKind::Intrinsic { kind, args, imms } => {
                let mut ivals = Vec::with_capacity(args.len());
                for a in args {
                    ivals.push(self.lower_expr(a));
                }
                if ir_ty == IrType::Void {
                    self.emit_void(InstKind::Intrinsic {
                        kind: *kind,
                        args: ivals,
                        imms: imms.clone(),
                    });
                    self.emit_const(IrType::U16, 0)
                } else {
                    self.emit(
                        ir_ty,
                        InstKind::Intrinsic {
                            kind: *kind,
                            args: ivals,
                            imms: imms.clone(),
                        },
                    )
                }
            }
        }
    }

    fn resolve_call_target(&mut self, callee: &TypedExpr) -> CallTarget {
        match &callee.kind {
            TypedExprKind::Var(sym) => {
                let s = &self.unit.symbols[sym.0 as usize];
                if matches!(s.kind, SymKind::Func) {
                    return CallTarget::Direct(s.asm_name.clone());
                }
            }
            TypedExprKind::Cast { expr: inner } => {
                if let TypedExprKind::Var(sym) = &inner.kind {
                    let s = &self.unit.symbols[sym.0 as usize];
                    if matches!(s.kind, SymKind::Func) {
                        return CallTarget::Direct(s.asm_name.clone());
                    }
                }
            }
            _ => {}
        }
        let v = self.lower_expr(callee);
        CallTarget::Indirect(v)
    }

    fn widen_to_16(&mut self, val: ValueId, ty: TypeId) -> ValueId {
        let vty = self.func.val_ty(val);
        if !vty.is_8bit() {
            return val;
        }
        if self.unit.types.is_signed(ty) {
            self.emit(IrType::I16, InstKind::SExt { val })
        } else {
            self.emit(IrType::U16, InstKind::ZExt { val })
        }
    }

    fn convert_val(&mut self, val: ValueId, from_ty: TypeId, to_ty: TypeId) -> ValueId {
        let dst_ir = lower_type(&self.unit.types, to_ty);
        if dst_ir == IrType::Void {
            return val;
        }
        if self.unit.types.is_bool(to_ty) {
            return self.emit(IrType::U8, InstKind::BoolNorm { val });
        }
        let src_ir = self.func.val_ty(val);
        if src_ir == dst_ir {
            return val;
        }
        match (src_ir.is_8bit(), dst_ir.is_8bit()) {
            (true, false) => {
                if self.unit.types.is_signed(from_ty) {
                    self.emit(dst_ir, InstKind::SExt { val })
                } else {
                    self.emit(dst_ir, InstKind::ZExt { val })
                }
            }
            (false, true) => self.emit(dst_ir, InstKind::Trunc { val }),
            _ => val, // same width, signedness reinterpretation only
        }
    }
}
