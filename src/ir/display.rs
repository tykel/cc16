use std::fmt::Write;

use crate::ir::*;

pub fn format_module(m: &IrModule) -> String {
    let mut out = String::new();
    for g in &m.globals {
        let _ = writeln!(out, "global {} = {:?}", g.asm_name, g.init);
    }
    for (lbl, bytes) in &m.strings {
        let _ = writeln!(out, "string {} = {} bytes", lbl, bytes.len());
    }
    if !m.globals.is_empty() || !m.strings.is_empty() {
        out.push('\n');
    }
    for (idx, f) in m.funcs.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        format_func_into(f, &mut out);
    }
    out
}

pub fn format_func(f: &IrFunc) -> String {
    let mut out = String::new();
    format_func_into(f, &mut out);
    out
}

fn format_func_into(f: &IrFunc, out: &mut String) {
    let _ = write!(out, "func {} (", f.name);
    let mut first = true;
    if let Some(sp) = f.sret_param {
        let _ = write!(out, "sret %v{}: ptr", sp.0);
        first = false;
    }
    for p in &f.params {
        if !first {
            out.push_str(", ");
        }
        first = false;
        if let Some(sz) = p.byval_size {
            let _ = write!(out, "%v{}: byval({})", p.val.0, sz);
        } else {
            let _ = write!(out, "%v{}: {:?}", p.val.0, p.ty);
        }
    }
    if f.is_variadic {
        if !first {
            out.push_str(", ");
        }
        out.push_str("...");
    }
    let _ = writeln!(out, ") -> {:?} {{", f.ret_ty);
    for a in &f.allocas {
        let _ = writeln!(
            out,
            "  alloca %a{}: size={} align={} ({})",
            a.id.0, a.size, a.align, a.name
        );
    }
    for bb in &f.blocks {
        let _ = writeln!(out, "bb{}:", bb.id.0);
        for phi in &bb.phis {
            let _ = write!(out, "  %v{} = phi {:?} ", phi.dst.0, phi.ty);
            for (idx, (pred, val)) in phi.incoming.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "[bb{}, %v{}]", pred.0, val.0);
            }
            out.push('\n');
        }
        for inst in &bb.insts {
            out.push_str("  ");
            if let Some(d) = inst.dst {
                let _ = write!(out, "%v{} = ", d.0);
            }
            match &inst.kind {
                InstKind::Const(v) => {
                    let _ = writeln!(out, "const {:?} {}", inst.ty, v);
                }
                InstKind::Undef => {
                    let _ = writeln!(out, "undef {:?}", inst.ty);
                }
                InstKind::GlobalAddr(s) => {
                    let _ = writeln!(out, "global_addr {}", s);
                }
                InstKind::StackAddr(a) => {
                    let _ = writeln!(out, "stack_addr %a{}", a.0);
                }
                InstKind::Load { ptr, ty, volatile } => {
                    let v = if *volatile { " volatile" } else { "" };
                    let _ = writeln!(out, "load{} {:?} %v{}", v, ty, ptr.0);
                }
                InstKind::Store {
                    ptr,
                    val,
                    ty,
                    volatile,
                } => {
                    let v = if *volatile { " volatile" } else { "" };
                    let _ = writeln!(out, "store{} {:?} %v{}, %v{}", v, ty, val.0, ptr.0);
                }
                InstKind::BinOp { op, lhs, rhs } => {
                    let _ = writeln!(out, "{:?} {:?} %v{}, %v{}", op, inst.ty, lhs.0, rhs.0);
                }
                InstKind::UnaryOp { op, val } => {
                    let _ = writeln!(out, "{:?} {:?} %v{}", op, inst.ty, val.0);
                }
                InstKind::ICmp { pred, lhs, rhs } => {
                    let _ = writeln!(out, "icmp {:?} %v{}, %v{}", pred, lhs.0, rhs.0);
                }
                InstKind::ZExt { val } => {
                    let _ = writeln!(out, "zext {:?} %v{}", inst.ty, val.0);
                }
                InstKind::SExt { val } => {
                    let _ = writeln!(out, "sext {:?} %v{}", inst.ty, val.0);
                }
                InstKind::Trunc { val } => {
                    let _ = writeln!(out, "trunc {:?} %v{}", inst.ty, val.0);
                }
                InstKind::BoolNorm { val } => {
                    let _ = writeln!(out, "bool_norm %v{}", val.0);
                }
                InstKind::Call {
                    callee,
                    args,
                    variadic,
                    sret,
                    ..
                } => {
                    let cname = match callee {
                        CallTarget::Direct(s) => s.clone(),
                        CallTarget::Indirect(v) => format!("%v{}", v.0),
                    };
                    let _ = write!(out, "call {} (", cname);
                    if let Some((sp, sz)) = sret {
                        let _ = write!(out, "sret(%v{}, {}), ", sp.0, sz);
                    }
                    for (idx, a) in args.iter().enumerate() {
                        if idx > 0 {
                            out.push_str(", ");
                        }
                        match a {
                            CallArg::Scalar(v) => {
                                let _ = write!(out, "%v{}", v.0);
                            }
                            CallArg::ByVal { ptr, size } => {
                                let _ = write!(out, "byval(%v{}, {})", ptr.0, size);
                            }
                        }
                    }
                    let va = if *variadic { " [variadic]" } else { "" };
                    let _ = writeln!(out, "){}", va);
                }
                InstKind::MemCpy { dst, src, size } => {
                    let _ = writeln!(out, "memcpy %v{}, %v{}, {}", dst.0, src.0, size);
                }
                InstKind::MemSet { dst, val, size } => {
                    let _ = writeln!(out, "memset %v{}, {}, {}", dst.0, val, size);
                }
                InstKind::VaStart => {
                    let _ = writeln!(out, "va_start");
                }
                InstKind::Intrinsic { kind, args, imms } => {
                    let _ = write!(out, "intrinsic {:?} args=[", kind);
                    for (i, a) in args.iter().enumerate() {
                        if i > 0 {
                            out.push_str(", ");
                        }
                        let _ = write!(out, "%v{}", a.0);
                    }
                    let _ = writeln!(out, "] imms={:?}", imms);
                }
                InstKind::InlineAsm(s) => {
                    let _ = writeln!(out, "asm {:?}", s);
                }
            }
        }
        out.push_str("  ");
        match &bb.term {
            Terminator::Br(t) => {
                let _ = writeln!(out, "br bb{}", t.0);
            }
            Terminator::CondBr {
                cond,
                then_bb,
                else_bb,
            } => {
                let _ = writeln!(out, "cond_br %v{}, bb{}, bb{}", cond.0, then_bb.0, else_bb.0);
            }
            Terminator::Switch {
                val,
                default_bb,
                cases,
            } => {
                let _ = write!(out, "switch %v{}, default bb{} [", val.0, default_bb.0);
                for (i, (c, b)) in cases.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    let _ = write!(out, "{}: bb{}", c, b.0);
                }
                let _ = writeln!(out, "]");
            }
            Terminator::Ret(Some(v)) => {
                let _ = writeln!(out, "ret %v{}", v.0);
            }
            Terminator::Ret(None) => {
                let _ = writeln!(out, "ret void");
            }
            Terminator::Unreachable => {
                let _ = writeln!(out, "unreachable");
            }
        }
    }
    let _ = writeln!(out, "}}");
}
