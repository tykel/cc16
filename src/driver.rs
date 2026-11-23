use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::backend::codegen_module;
use crate::cli::{discover_as16, discover_sysroot, CliOptions, CompileMode, OptLevel};
use crate::diag::{DiagBag, SourceMap};
use crate::frontend::{lexer, parser, sema};
use crate::ir;
use crate::o16::{scan_o16, O16Summary};
use crate::opt;
use crate::pp::{render_tokens, PpConfig, Preprocessor};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn make_temp_dir() -> Result<PathBuf, String> {
    let pid = std::process::id();
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("cc16_build_{}_{}", pid, seq));
    fs::create_dir_all(&dir)
        .map_err(|e| format!("failed to create temp dir '{}': {}", dir.display(), e))?;
    Ok(dir)
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn run_driver(opts: &CliOptions) -> Result<(), String> {
    if opts.inputs.is_empty() {
        return Err("no input files".to_string());
    }

    let sysroot = discover_sysroot(opts.sysroot.as_deref());
    let mut sys_include_dirs = Vec::new();
    if let Some(ref sr) = sysroot {
        let inc = sr.join("include");
        if inc.is_dir() {
            sys_include_dirs.push(inc);
        }
    }

    let pp_cfg = PpConfig {
        include_dirs: opts.include_dirs.clone(),
        sys_include_dirs,
        defines: opts.defines.clone(),
        undefs: opts.undefs.clone(),
        ..PpConfig::default()
    };

    match opts.mode {
        CompileMode::Preprocess => {
            let mut sm = SourceMap::new();
            let mut diags = DiagBag::new();
            let mut pp = Preprocessor::new(pp_cfg, &mut sm, &mut diags);
            let mut all_tokens = Vec::new();
            for inp in &opts.inputs {
                all_tokens.extend(pp.preprocess_file(inp));
            }
            if diags.has_errors() {
                return Err(diags.render_all(&sm));
            }
            let text = render_tokens(&all_tokens);
            if let Some(ref out_p) = opts.output {
                fs::write(out_p, format!("{}\n", text))
                    .map_err(|e| format!("cannot write '{}': {}", out_p.display(), e))?;
            } else {
                println!("{}", text);
            }
            Ok(())
        }
        CompileMode::Assemble => {
            if opts.inputs.len() > 1 && opts.output.is_some() {
                return Err("cannot specify '-o' with multiple input files and '-S'".to_string());
            }
            for inp in &opts.inputs {
                let (asm, ir_text) = compile_c_file(inp, &pp_cfg, opts.opt_level)?;
                if opts.emit_ir {
                    eprintln!("; === IR for {} ===\n{}", inp.display(), ir_text);
                }
                let out_path = opts
                    .output
                    .clone()
                    .unwrap_or_else(|| inp.with_extension("s"));
                fs::write(&out_path, asm)
                    .map_err(|e| format!("cannot write '{}': {}", out_path.display(), e))?;
            }
            Ok(())
        }
        CompileMode::CompileObj => {
            if opts.inputs.len() > 1 && opts.output.is_some() {
                return Err("cannot specify '-o' with multiple input files and '-c'".to_string());
            }
            let as16 = discover_as16(opts.as16_path.as_deref())?;
            let tmp = TempDirGuard(make_temp_dir()?);

            for (idx, inp) in opts.inputs.iter().enumerate() {
                let out_path = opts
                    .output
                    .clone()
                    .unwrap_or_else(|| inp.with_extension("o16"));
                let ext = inp.extension().and_then(|e| e.to_str()).unwrap_or("");
                if ext == "s" || ext == "asm" {
                    run_as16_compile(&as16, inp, &out_path)?;
                } else {
                    let (asm, ir_text) = compile_c_file(inp, &pp_cfg, opts.opt_level)?;
                    if opts.emit_ir {
                        eprintln!("; === IR for {} ===\n{}", inp.display(), ir_text);
                    }
                    let tmp_s = tmp.0.join(format!("unit_{}.s", idx));
                    fs::write(&tmp_s, asm)
                        .map_err(|e| format!("cannot write temp '{}': {}", tmp_s.display(), e))?;
                    run_as16_compile(&as16, &tmp_s, &out_path)?;
                }
            }
            Ok(())
        }
        CompileMode::Link => {
            let as16 = discover_as16(opts.as16_path.as_deref())?;
            let tmp = TempDirGuard(make_temp_dir()?);

            let mut user_objs: Vec<PathBuf> = Vec::new();
            for (idx, inp) in opts.inputs.iter().enumerate() {
                let ext = inp.extension().and_then(|e| e.to_str()).unwrap_or("");
                match ext {
                    "o16" => user_objs.push(inp.clone()),
                    "s" | "asm" => {
                        let obj = tmp.0.join(format!("user_{}.o16", idx));
                        run_as16_compile(&as16, inp, &obj)?;
                        user_objs.push(obj);
                    }
                    _ => {
                        let (asm, ir_text) = compile_c_file(inp, &pp_cfg, opts.opt_level)?;
                        if opts.emit_ir {
                            eprintln!("; === IR for {} ===\n{}", inp.display(), ir_text);
                        }
                        let tmp_s = tmp.0.join(format!("user_{}.s", idx));
                        let obj = tmp.0.join(format!("user_{}.o16", idx));
                        fs::write(&tmp_s, asm)
                            .map_err(|e| format!("cannot write '{}': {}", tmp_s.display(), e))?;
                        run_as16_compile(&as16, &tmp_s, &obj)?;
                        user_objs.push(obj);
                    }
                }
            }

            let mut link_order: Vec<PathBuf> = Vec::new();

            if !opts.nostdlib {
                let sr = sysroot.ok_or_else(|| {
                    "could not locate cc16 sysroot (pass --sysroot <dir> or -nostdlib)".to_string()
                })?;
                let rt_dir = sr.join("runtime");

                // 1. Always link crt0.o16 FIRST (at 0x0000 for both .c16 and --raw!)
                let crt0_obj = tmp.0.join("crt0.o16");
                run_as16_compile(&as16, &rt_dir.join("crt0.s"), &crt0_obj)?;
                link_order.push(crt0_obj.clone());
                link_order.extend(user_objs.iter().cloned());

                // 2. Lazy static-archive-style resolution over runtime & mini-libc units
                let archive_units: &[(&str, bool)] = &[
                    ("rt16.s", false),
                    ("string.c", true),
                    ("ctype.c", true),
                    ("stdlib_core.c", true),
                    ("malloc.c", true),
                    ("stdio.c", true),
                ];

                let mut defined: HashSet<String> = HashSet::new();
                let mut referenced: HashSet<String> = HashSet::new();

                for obj in &link_order {
                    let sum = scan_o16(obj)?;
                    defined.extend(sum.defined_globals);
                    referenced.extend(sum.referenced_globals);
                }

                // Compile archive units only if there are unresolved external symbols!
                let mut unresolved: HashSet<String> =
                    referenced.difference(&defined).cloned().collect();

                if !unresolved.is_empty() {
                    let mut compiled_archive: Vec<(PathBuf, O16Summary)> = Vec::new();
                    let mut sym_to_unit: HashMap<String, usize> = HashMap::new();

                    for (u_idx, &(fname, is_c)) in archive_units.iter().enumerate() {
                        let src_path = rt_dir.join(fname);
                        if !src_path.is_file() {
                            continue;
                        }
                        let obj_path = tmp.0.join(format!("rt_{}.o16", u_idx));
                        if is_c {
                            let (asm, _) = compile_c_file(&src_path, &pp_cfg, opts.opt_level)?;
                            let s_path = tmp.0.join(format!("rt_{}.s", u_idx));
                            fs::write(&s_path, asm)
                                .map_err(|e| format!("write '{}': {}", s_path.display(), e))?;
                            run_as16_compile(&as16, &s_path, &obj_path)?;
                        } else {
                            run_as16_compile(&as16, &src_path, &obj_path)?;
                        }
                        let sum = scan_o16(&obj_path)?;
                        let idx = compiled_archive.len();
                        for g in &sum.defined_globals {
                            sym_to_unit.entry(g.clone()).or_insert(idx);
                        }
                        compiled_archive.push((obj_path, sum));
                    }

                    // Fixed-point worklist pulling in only needed archive objects
                    let mut included_units: HashSet<usize> = HashSet::new();
                    loop {
                        let mut added_any = false;
                        let pending: Vec<String> = unresolved.iter().cloned().collect();
                        for sym in pending {
                            if let Some(&uidx) = sym_to_unit.get(&sym) {
                                if included_units.insert(uidx) {
                                    let (ref obj_p, ref sum) = compiled_archive[uidx];
                                    link_order.push(obj_p.clone());
                                    defined.extend(sum.defined_globals.iter().cloned());
                                    referenced.extend(sum.referenced_globals.iter().cloned());
                                    added_any = true;
                                }
                            }
                        }
                        unresolved = referenced.difference(&defined).cloned().collect();
                        if !added_any || unresolved.is_empty() {
                            break;
                        }
                    }

                    // 3. If `___heap_start` is referenced, link `heap_end.o16` LAST!
                    if unresolved.contains("___heap_start") {
                        let heap_obj = tmp.0.join("heap_end.o16");
                        run_as16_compile(&as16, &rt_dir.join("heap_end.s"), &heap_obj)?;
                        link_order.push(heap_obj);
                    }
                }
            } else {
                link_order.extend(user_objs);
            }

            let out_path = opts.output.clone().unwrap_or_else(|| {
                PathBuf::from(if opts.raw { "a.raw" } else { "a.c16" })
            });
            run_as16_link(&as16, &link_order, &out_path, opts.raw)?;
            Ok(())
        }
    }
}

pub fn compile_c_file(
    path: &Path,
    pp_cfg: &PpConfig,
    opt_level: OptLevel,
) -> Result<(String, String), String> {
    let mut sm = SourceMap::new();
    let mut diags = DiagBag::new();
    let mut pp = Preprocessor::new(pp_cfg.clone(), &mut sm, &mut diags);
    let pp_toks = pp.preprocess_file(path);
    let toks = lexer::lex_tokens(&pp_toks, &mut diags);
    let tu = parser::parse(&toks, &mut diags);
    let unit = sema::check(&tu, &mut diags);
    if diags.has_errors() {
        return Err(diags.render_all(&sm));
    }
    let mut module = ir::lower::lower_unit(&unit);
    opt::optimize(&mut module, opt_level);
    let ir_text = ir::display::format_module(&module);
    let asm = codegen_module(&module, opt_level);
    Ok((asm, ir_text))
}

fn run_as16_compile(as16: &Path, src: &Path, out: &Path) -> Result<(), String> {
    let res = Command::new(as16)
        .arg("-c")
        .arg("-o")
        .arg(out)
        .arg(src)
        .output()
        .map_err(|e| format!("failed to run '{}': {}", as16.display(), e))?;
    if !res.status.success() {
        return Err(format!(
            "as16 failed assembling '{}':\n{}{}",
            src.display(),
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr)
        ));
    }
    Ok(())
}

fn run_as16_link(as16: &Path, objs: &[PathBuf], out: &Path, raw: bool) -> Result<(), String> {
    let mut cmd = Command::new(as16);
    if raw {
        cmd.arg("-r");
    }
    cmd.arg("-o").arg(out);
    for o in objs {
        cmd.arg(o);
    }
    let res = cmd
        .output()
        .map_err(|e| format!("failed to run '{}': {}", as16.display(), e))?;
    if !res.status.success() {
        return Err(format!(
            "as16 failed linking '{}':\n{}{}",
            out.display(),
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr)
        ));
    }
    Ok(())
}
