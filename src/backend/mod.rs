pub mod emit;
pub mod frame;
pub mod isel;
pub mod liveness;
pub mod mir;
pub mod peephole;
pub mod regalloc;

use crate::cli::OptLevel;
use crate::ir::IrModule;

/// Runs full Chip16 code generation (ISel -> IRC Register Allocation -> Frame Finalization
/// -> Peephole -> as16 Assembly Emission) for an optimized SSA `IrModule`.
pub fn codegen_module(module: &IrModule, opt_level: OptLevel) -> String {
    let mut mfuncs = Vec::with_capacity(module.funcs.len());
    for (idx, func) in module.funcs.iter().enumerate() {
        let prefix = format!(".Lf{}", idx);
        let mut mf = isel::select_func(func, &prefix);
        regalloc::allocate_registers(&mut mf);
        frame::finalize_frame(&mut mf);
        if opt_level != OptLevel::O0 {
            peephole::run_peephole(&mut mf);
        }
        mfuncs.push(mf);
    }
    emit::emit_module(module, &mfuncs)
}
