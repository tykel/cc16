pub mod backend;
pub mod cli;
pub mod diag;
pub mod driver;
pub mod frontend;
pub mod ir;
pub mod o16;
pub mod opt;
pub mod pp;

use std::path::Path;

use crate::cli::OptLevel;
use crate::diag::{DiagBag, SourceMap};
use crate::pp::{PpConfig, Preprocessor};

/// High-level convenience helper compiling a C source string to `as16` assembly.
pub fn compile_str_to_asm(
    name: &str,
    src: &str,
    base_dir: Option<&Path>,
    pp_cfg: PpConfig,
    opt_level: OptLevel,
) -> Result<(String, String), String> {
    let mut sm = SourceMap::new();
    let mut diags = DiagBag::new();
    let mut pp = Preprocessor::new(pp_cfg, &mut sm, &mut diags);
    let pp_toks = pp.preprocess_str(name, src, base_dir);
    let toks = frontend::lexer::lex_tokens(&pp_toks, &mut diags);
    let tu = frontend::parser::parse(&toks, &mut diags);
    let unit = frontend::sema::check(&tu, &mut diags);
    if diags.has_errors() {
        return Err(diags.render_all(&sm));
    }
    let mut module = ir::lower::lower_unit(&unit);
    opt::optimize(&mut module, opt_level);
    let ir_text = ir::display::format_module(&module);
    let asm = backend::codegen_module(&module, opt_level);
    Ok((asm, ir_text))
}
