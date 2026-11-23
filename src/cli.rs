use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptLevel {
    O0,
    O1,
    O2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompileMode {
    /// `-E`: preprocess only
    Preprocess,
    /// `-S`: compile to `.s` assembly
    Assemble,
    /// `-c`: compile/assemble to `.o16` object
    CompileObj,
    /// default: compile/assemble & link to `.c16` (or raw ROM with `--raw`)
    Link,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOptions {
    pub inputs: Vec<PathBuf>,
    pub output: Option<PathBuf>,
    pub mode: CompileMode,
    pub opt_level: OptLevel,
    pub include_dirs: Vec<PathBuf>,
    pub defines: Vec<(String, Option<String>)>,
    pub undefs: Vec<String>,
    pub emit_ir: bool,
    pub raw: bool,
    pub nostdlib: bool,
    pub wall: bool,
    pub as16_path: Option<PathBuf>,
    pub sysroot: Option<PathBuf>,
    pub show_help: bool,
    pub show_version: bool,
}

impl Default for CliOptions {
    fn default() -> Self {
        Self {
            inputs: Vec::new(),
            output: None,
            mode: CompileMode::Link,
            opt_level: OptLevel::O1,
            include_dirs: Vec::new(),
            defines: Vec::new(),
            undefs: Vec::new(),
            emit_ir: false,
            raw: false,
            nostdlib: false,
            wall: false,
            as16_path: None,
            sysroot: None,
            show_help: false,
            show_version: false,
        }
    }
}

pub fn help_text() -> &'static str {
    "\
Usage: cc16 [options] file...

Options:
  -o <file>         Write output to <file>
  -E                Preprocess only
  -S                Compile to as16 assembly (.s)
  -c                Compile/assemble to relocatable object (.o16)
  -O0, -O1, -O2     Set optimization level (default: -O1)
  -I <dir>          Add directory to include search path
  -D <name>[=<val>] Predefine macro <name>
  -U <name>         Undefine macro <name>
  --emit-ir         Dump SSA IR to stderr/output
  --raw, -r         Emit raw ROM image without .c16 header
  --as16 <path>     Path to as16 binary (version 1.1.0+ with -c support)
  --sysroot <dir>   Path to cc16 sysroot containing include/ and runtime/
  -nostdlib         Do not link crt0/runtime/mini-libc automatically
  -Wall             Enable extra warnings
  -h, --help        Display this help text
  --version         Display compiler version
"
}

pub fn version_text() -> &'static str {
    concat!("cc16 ", env!("CARGO_PKG_VERSION"), " (Chip16 C99 compiler)")
}

pub fn parse_args<I, S>(args: I) -> Result<CliOptions, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut opts = CliOptions::default();
    let args: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let mut i = 0;

    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "-h" | "--help" => opts.show_help = true,
            "--version" => opts.show_version = true,
            "-E" => opts.mode = CompileMode::Preprocess,
            "-S" => opts.mode = CompileMode::Assemble,
            "-c" => opts.mode = CompileMode::CompileObj,
            "-O0" => opts.opt_level = OptLevel::O0,
            "-O" | "-O1" => opts.opt_level = OptLevel::O1,
            "-O2" => opts.opt_level = OptLevel::O2,
            "--emit-ir" => opts.emit_ir = true,
            "-r" | "--raw" => opts.raw = true,
            "-nostdlib" => opts.nostdlib = true,
            "-Wall" => opts.wall = true,
            "-o" => {
                i += 1;
                let val = args.get(i).ok_or("missing filename after '-o'")?;
                opts.output = Some(PathBuf::from(val));
            }
            "-I" => {
                i += 1;
                let val = args.get(i).ok_or("missing directory after '-I'")?;
                opts.include_dirs.push(PathBuf::from(val));
            }
            "-D" => {
                i += 1;
                let val = args.get(i).ok_or("missing macro definition after '-D'")?;
                opts.defines.push(parse_define(val)?);
            }
            "-U" => {
                i += 1;
                let val = args.get(i).ok_or("missing macro name after '-U'")?;
                opts.undefs.push(val.clone());
            }
            "--as16" => {
                i += 1;
                let val = args.get(i).ok_or("missing path after '--as16'")?;
                opts.as16_path = Some(PathBuf::from(val));
            }
            "--sysroot" => {
                i += 1;
                let val = args.get(i).ok_or("missing directory after '--sysroot'")?;
                opts.sysroot = Some(PathBuf::from(val));
            }
            _ if arg.starts_with("-o") && arg.len() > 2 => {
                opts.output = Some(PathBuf::from(&arg[2..]));
            }
            _ if arg.starts_with("-I") && arg.len() > 2 => {
                opts.include_dirs.push(PathBuf::from(&arg[2..]));
            }
            _ if arg.starts_with("-D") && arg.len() > 2 => {
                opts.defines.push(parse_define(&arg[2..])?);
            }
            _ if arg.starts_with("-U") && arg.len() > 2 => {
                opts.undefs.push(arg[2..].to_string());
            }
            _ if arg.starts_with("--as16=") => {
                opts.as16_path = Some(PathBuf::from(&arg["--as16=".len()..]));
            }
            _ if arg.starts_with("--sysroot=") => {
                opts.sysroot = Some(PathBuf::from(&arg["--sysroot=".len()..]));
            }
            _ if arg.starts_with('-') && arg != "-" => {
                return Err(format!("unrecognized option '{}'", arg));
            }
            _ => opts.inputs.push(PathBuf::from(arg)),
        }
        i += 1;
    }

    Ok(opts)
}

fn parse_define(s: &str) -> Result<(String, Option<String>), String> {
    if s.is_empty() {
        return Err("empty macro name in '-D'".to_string());
    }
    if let Some((name, val)) = s.split_once('=') {
        if name.is_empty() {
            return Err(format!("invalid macro definition '{}'", s));
        }
        Ok((name.to_string(), Some(val.to_string())))
    } else {
        Ok((s.to_string(), None))
    }
}

/// Checks whether an `as16` binary supports `-c` relocatable `.o16` object compilation.
pub fn check_as16_supports_objects(as16: &Path) -> bool {
    let out = match Command::new(as16).arg("--help").output() {
        Ok(o) => o,
        Err(_) => return false,
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    stdout.contains("-c") || stderr.contains("-c")
}

/// Discovers an `as16` binary that supports `-c`/`.o16` linking.
pub fn discover_as16(explicit: Option<&Path>) -> Result<PathBuf, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = explicit {
        candidates.push(p.to_path_buf());
    } else {
        if let Ok(env_p) = env::var("CC16_AS16") {
            if !env_p.is_empty() {
                candidates.push(PathBuf::from(env_p));
            }
        }
        // Sibling `../as16/as16` relative to cargo manifest dir or current executable
        let manifest_sibling = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("as16")
            .join("as16");
        candidates.push(manifest_sibling);
        if let Ok(exe) = env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("as16"));
                candidates.push(dir.join("..").join("..").join("..").join("as16").join("as16"));
            }
        }
        candidates.push(PathBuf::from("as16"));
    }

    let mut saw_legacy = None;
    for cand in candidates {
        if check_as16_supports_objects(&cand) {
            return Ok(cand);
        }
        // Detect older `as16` binary present on disk/PATH for a better error message
        if Command::new(&cand).arg("--help").output().is_ok() && saw_legacy.is_none() {
            saw_legacy = Some(cand);
        }
    }

    if let Some(old) = saw_legacy {
        Err(format!(
            "found as16 at '{}', but it lacks '-c'/'.o16' support (requires as16 1.1.0+); pass --as16 <path> or set CC16_AS16",
            old.display()
        ))
    } else {
        Err("could not locate 'as16' (requires as16 1.1.0+ with '-c' support); pass --as16 <path> or set CC16_AS16".to_string())
    }
}

pub fn discover_sysroot(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Some(p.to_path_buf());
    }
    if let Ok(env_p) = env::var("CC16_SYSROOT") {
        if !env_p.is_empty() {
            return Some(PathBuf::from(env_p));
        }
    }
    let manifest_sysroot = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("sysroot");
    if manifest_sysroot.is_dir() {
        return Some(manifest_sysroot);
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            for rel in ["sysroot", "../sysroot", "../../sysroot"] {
                let p = dir.join(rel);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gcc_style_flags() {
        let opts = parse_args([
            "-O2",
            "-I",
            "inc1",
            "-Iinc2",
            "-DFOO=42",
            "-D",
            "BAR",
            "-UOLD",
            "-c",
            "-o",
            "out.o16",
            "--emit-ir",
            "--raw",
            "-Wall",
            "a.c",
            "b.s",
        ])
        .unwrap();

        assert_eq!(opts.opt_level, OptLevel::O2);
        assert_eq!(opts.mode, CompileMode::CompileObj);
        assert_eq!(opts.output, Some(PathBuf::from("out.o16")));
        assert_eq!(
            opts.include_dirs,
            vec![PathBuf::from("inc1"), PathBuf::from("inc2")]
        );
        assert_eq!(
            opts.defines,
            vec![
                ("FOO".to_string(), Some("42".to_string())),
                ("BAR".to_string(), None),
            ]
        );
        assert_eq!(opts.undefs, vec!["OLD".to_string()]);
        assert!(opts.emit_ir);
        assert!(opts.raw);
        assert!(opts.wall);
        assert_eq!(opts.inputs, vec![PathBuf::from("a.c"), PathBuf::from("b.s")]);
    }

    #[test]
    fn rejects_unknown_flag() {
        let err = parse_args(["--bogus"]).unwrap_err();
        assert!(err.contains("unrecognized option"));
    }

    #[test]
    fn discovers_local_as16_with_object_support() {
        let as16 = discover_as16(None).expect("local as16 1.1.0 should be discovered");
        assert!(check_as16_supports_objects(&as16));
    }
}
