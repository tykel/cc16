use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use crate::backend::codegen_module;
use crate::cli::{discover_as16, discover_ld16, discover_sysroot, CliOptions, CompileMode, OptLevel};
use crate::diag::{DiagBag, SourceMap};
use crate::frontend::{lexer, parser, sema};
use crate::ir;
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

const RUNTIME_ARCHIVE_UNITS: &[(&str, bool)] = &[
    ("rt16.s", false),
    ("string.c", true),
    ("ctype.c", true),
    ("stdlib_core.c", true),
    ("malloc.c", true),
    ("stdio.c", true),
];

fn fnv1a_update(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

fn hash_file_meta(mut h: u64, path: &Path) -> u64 {
    h = fnv1a_update(h, path.to_string_lossy().as_bytes());
    if let Ok(meta) = fs::metadata(path) {
        h = fnv1a_update(h, &meta.len().to_le_bytes());
        if let Ok(modified) = meta.modified() {
            if let Ok(dur) = modified.duration_since(UNIX_EPOCH) {
                h = fnv1a_update(h, &dur.as_secs().to_le_bytes());
                h = fnv1a_update(h, &dur.subsec_nanos().to_le_bytes());
            }
        }
    }
    h
}

fn crt0_cache_key(crt0_path: &Path, as16: &Path) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    h = hash_file_meta(h, as16);
    if let Ok(exe) = std::env::current_exe() {
        h = hash_file_meta(h, &exe);
    }
    hash_file_meta(h, crt0_path)
}

fn lib_cache_key(sr: &Path, as16: &Path, ld16: &Path, opt_level: OptLevel) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    h = fnv1a_update(
        h,
        match opt_level {
            OptLevel::O0 => b"O0",
            OptLevel::O1 => b"O1",
            OptLevel::O2 => b"O2",
        },
    );
    h = hash_file_meta(h, as16);
    h = hash_file_meta(h, ld16);
    if let Ok(exe) = std::env::current_exe() {
        h = hash_file_meta(h, &exe);
    }
    let rt_dir = sr.join("runtime");
    for &(fname, _) in RUNTIME_ARCHIVE_UNITS {
        h = hash_file_meta(h, &rt_dir.join(fname));
    }
    let inc_dir = sr.join("include");
    if let Ok(entries) = fs::read_dir(&inc_dir) {
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        paths.sort();
        for p in paths {
            h = hash_file_meta(h, &p);
        }
    }
    h
}

fn publish_cache_file(src: &Path, dst: &Path) -> Result<(), String> {
    let tmp_dst = dst.with_extension(format!(
        "tmp.{}.{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::copy(src, &tmp_dst)
        .map_err(|e| format!("failed to stage cache file '{}': {}", tmp_dst.display(), e))?;
    if fs::rename(&tmp_dst, dst).is_err() {
        let _ = fs::remove_file(&tmp_dst);
    }
    Ok(())
}

/// Builds (or reuses cached) `crt0.o16` and `libcc16.a16` for the given sysroot & opt level.
fn ensure_sysroot_runtime(
    sr: &Path,
    as16: &Path,
    ld16: &Path,
    opt_level: OptLevel,
    init_sp: bool,
    tmp_dir: &Path,
) -> Result<(PathBuf, PathBuf), String> {
    let cache_dir = std::env::temp_dir().join("cc16_sysroot_cache");
    let _ = fs::create_dir_all(&cache_dir);

    let rt_dir = sr.join("runtime");
    let crt0_src = rt_dir.join(if init_sp { "crt0_init_sp.s" } else { "crt0.s" });
    let crt0_key = crt0_cache_key(&crt0_src, as16);
    let lib_key = lib_cache_key(sr, as16, ld16, opt_level);
    let cached_crt0 = cache_dir.join(format!("crt0_{:016x}.o16", crt0_key));
    let cached_lib = cache_dir.join(format!("libcc16_{:016x}.a16", lib_key));

    let crt0_out = if cached_crt0.is_file() {
        cached_crt0
    } else {
        let tmp_crt0 = tmp_dir.join("crt0.o16");
        run_as16_compile(as16, &crt0_src, &tmp_crt0)?;
        let _ = publish_cache_file(&tmp_crt0, &cached_crt0);
        if cached_crt0.is_file() {
            cached_crt0
        } else {
            tmp_crt0
        }
    };

    let lib_out = if cached_lib.is_file() {
        cached_lib
    } else {
        let inc_dir = sr.join("include");
        let rt_pp_cfg = PpConfig {
            sys_include_dirs: if inc_dir.is_dir() {
                vec![inc_dir]
            } else {
                Vec::new()
            },
            ..PpConfig::default()
        };

        let mut archive_objs: Vec<PathBuf> = Vec::new();
        for (u_idx, &(fname, is_c)) in RUNTIME_ARCHIVE_UNITS.iter().enumerate() {
            let src_path = rt_dir.join(fname);
            if !src_path.is_file() {
                continue;
            }
            let stem = Path::new(fname)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("rt");
            let obj_path = tmp_dir.join(format!("{}.o16", stem));
            if is_c {
                let (asm, _) = compile_c_file(&src_path, &rt_pp_cfg, opt_level)?;
                let s_path = tmp_dir.join(format!("rt_{}.s", u_idx));
                fs::write(&s_path, asm)
                    .map_err(|e| format!("write '{}': {}", s_path.display(), e))?;
                run_as16_compile(as16, &s_path, &obj_path)?;
            } else {
                run_as16_compile(as16, &src_path, &obj_path)?;
            }
            archive_objs.push(obj_path);
        }

        let tmp_lib = tmp_dir.join("libcc16.a16");
        run_ld16_archive(ld16, &archive_objs, &tmp_lib)?;
        let _ = publish_cache_file(&tmp_lib, &cached_lib);
        if cached_lib.is_file() {
            cached_lib
        } else {
            tmp_lib
        }
    };

    Ok((crt0_out, lib_out))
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
            let ld16 = discover_ld16(opts.ld16_path.as_deref())?;
            let tmp = TempDirGuard(make_temp_dir()?);

            let mut user_inputs: Vec<PathBuf> = Vec::new();
            for (idx, inp) in opts.inputs.iter().enumerate() {
                let ext = inp.extension().and_then(|e| e.to_str()).unwrap_or("");
                match ext {
                    "o16" | "a16" => user_inputs.push(inp.clone()),
                    "s" | "asm" => {
                        let obj = tmp.0.join(format!("user_{}.o16", idx));
                        run_as16_compile(&as16, inp, &obj)?;
                        user_inputs.push(obj);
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
                        user_inputs.push(obj);
                    }
                }
            }

            let mut link_inputs: Vec<PathBuf> = Vec::new();
            let mut stdlib_archive: Option<PathBuf> = None;

            if !opts.nostdlib {
                let sr = sysroot.ok_or_else(|| {
                    "could not locate cc16 sysroot (pass --sysroot <dir> or -nostdlib)".to_string()
                })?;
                let (crt0_obj, libcc16) = ensure_sysroot_runtime(
                    &sr,
                    &as16,
                    &ld16,
                    opts.opt_level,
                    opts.init_sp,
                    &tmp.0,
                )?;
                link_inputs.push(crt0_obj);
                link_inputs.extend(user_inputs);
                stdlib_archive = Some(libcc16);
            } else {
                link_inputs.extend(user_inputs);
            }

            let out_path = opts.output.clone().unwrap_or_else(|| {
                PathBuf::from(if opts.raw { "a.raw" } else { "a.c16" })
            });
            run_ld16_link(&ld16, &link_inputs, stdlib_archive.as_deref(), opts, &out_path)?;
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

fn run_ld16_archive(ld16: &Path, objs: &[PathBuf], out: &Path) -> Result<(), String> {
    let mut cmd = Command::new(ld16);
    cmd.arg("--archive").arg("-o").arg(out);
    for o in objs {
        cmd.arg(o);
    }
    let res = cmd
        .output()
        .map_err(|e| format!("failed to run '{}': {}", ld16.display(), e))?;
    if !res.status.success() {
        return Err(format!(
            "ld16 failed creating archive '{}':\n{}{}",
            out.display(),
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr)
        ));
    }
    Ok(())
}

fn run_ld16_link(
    ld16: &Path,
    inputs: &[PathBuf],
    stdlib_archive: Option<&Path>,
    opts: &CliOptions,
    out: &Path,
) -> Result<(), String> {
    let mut cmd = Command::new(ld16);
    if opts.raw {
        cmd.arg("--raw");
    }
    if opts.no_gc_sections {
        cmd.arg("--no-gc-sections");
    }
    if let Some(sr) = opts.stack_reserve {
        cmd.arg("--stack-reserve").arg(sr.to_string());
    }
    if let Some(ref map_p) = opts.map_path {
        cmd.arg("--map").arg(map_p);
    }
    for dir in &opts.lib_dirs {
        cmd.arg("-L").arg(dir);
    }
    cmd.arg("-o").arg(out);
    for inp in inputs {
        cmd.arg(inp);
    }
    for lib in &opts.libs {
        cmd.arg("-l").arg(lib);
    }
    if let Some(ar) = stdlib_archive {
        cmd.arg(ar);
    }

    let res = cmd
        .output()
        .map_err(|e| format!("failed to run '{}': {}", ld16.display(), e))?;
    if !res.status.success() {
        return Err(format!(
            "ld16 failed linking '{}':\n{}{}",
            out.display(),
            String::from_utf8_lossy(&res.stdout),
            String::from_utf8_lossy(&res.stderr)
        ));
    }
    Ok(())
}
