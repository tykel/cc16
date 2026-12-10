use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

use cc16::cli::{CliOptions, CompileMode, OptLevel};
use cc16::compile_str_to_asm;
use cc16::driver::run_driver;
use cc16::pp::PpConfig;

static SNAP_SEQ: AtomicU64 = AtomicU64::new(0);

#[test]
fn snapshot_leaf_function_zero_frame_overhead() {
    let (asm, _) = compile_str_to_asm(
        "leaf.c",
        "int add3(int a, int b, int c) { return a + b + c; }",
        None,
        PpConfig::default(),
        OptLevel::O2,
    )
    .unwrap();

    // At -O2, leaf function uses zero stack frame, zero callee-saved pushes, and 3-op/2-op add!
    assert!(asm.contains("_add3:"), "{}", asm);
    assert!(!asm.contains("subi rf"), "leaf func should have 0 frame:\n{}", asm);
    assert!(!asm.contains("push "), "leaf func should not save regs:\n{}", asm);
    assert!(asm.contains("add "), "{}", asm);
    assert!(asm.contains("ret"), "{}", asm);
}

#[test]
fn snapshot_peephole_jme_and_constant_fold() {
    let (asm, _) = compile_str_to_asm(
        "eq.c",
        "int ne_branch(int a, int b) { if (a != b) return 10; return 20; }",
        None,
        PpConfig::default(),
        OptLevel::O2,
    )
    .unwrap();
    assert!(asm.contains("jme "), "expected jme peephole:\n{}", asm);
    assert!(!asm.contains("subi rf"), "expected zero stack frame:\n{}", asm);
}

#[test]
fn lazy_archive_linking_keeps_trivial_rom_tiny() {
    let id = SNAP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("cc16_tiny_{}_{}", std::process::id(), id));
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("tiny.c");
    let rom = dir.join("tiny.c16");
    fs::write(&src, "int main(void) { return 42; }\n").unwrap();

    let opts = CliOptions {
        inputs: vec![src],
        output: Some(rom.clone()),
        mode: CompileMode::Link,
        opt_level: OptLevel::O2,
        ..CliOptions::default()
    };
    run_driver(&opts).unwrap();
    let size = fs::metadata(&rom).unwrap().len();
    let _ = fs::remove_dir_all(&dir);

    // 16B header + 12B crt0 + 8B main (`ldi r0, 0x002a; ret`) = 36 bytes!
    // Must NOT pull in unused stdio/malloc/string!
    assert_eq!(size, 36, "trivial ROM should be 36 bytes (got {} bytes)", size);
}

#[test]
fn crt0_init_sp_flag_controls_sp_initialization() {
    let id = SNAP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("cc16_init_sp_{}_{}", std::process::id(), id));
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("tiny.c");
    let rom_default = dir.join("default.c16");
    let rom_init_sp = dir.join("init_sp.c16");
    fs::write(&src, "int main(void) { return 42; }\n").unwrap();

    run_driver(&CliOptions {
        inputs: vec![src.clone()],
        output: Some(rom_default.clone()),
        mode: CompileMode::Link,
        opt_level: OptLevel::O2,
        ..CliOptions::default()
    })
    .unwrap();

    run_driver(&CliOptions {
        inputs: vec![src],
        output: Some(rom_init_sp.clone()),
        mode: CompileMode::Link,
        opt_level: OptLevel::O2,
        init_sp: true,
        ..CliOptions::default()
    })
    .unwrap();

    let default_bytes = fs::read(&rom_default).unwrap();
    let init_sp_bytes = fs::read(&rom_init_sp).unwrap();
    let _ = fs::remove_dir_all(&dir);

    // Default crt0: 16B header + 12B crt0 (`ldi rf, 0xfdf0; call _main; jmp .halt`) + 8B main = 36B
    assert_eq!(default_bytes.len(), 36);
    assert_eq!(&default_bytes[16..20], &[0x20, 0x0f, 0xf0, 0xfd]);

    // --init-sp crt0: 16B header + 16B crt0 (`ldi sp, 0xfdf0; ldi rf, 0xfdf0; ...`) + 8B main = 40B
    assert_eq!(init_sp_bytes.len(), 40);
    assert_eq!(&init_sp_bytes[16..20], &[0x21, 0x00, 0xf0, 0xfd]);
    assert_eq!(&init_sp_bytes[20..24], &[0x20, 0x0f, 0xf0, 0xfd]);
}

#[test]
fn snapshot_malloc_uses_static_heap_brk_init() {
    let sysroot = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("sysroot");
    let pp_cfg = PpConfig {
        sys_include_dirs: vec![sysroot.join("include")],
        ..PpConfig::default()
    };
    let (asm, _) = cc16::driver::compile_c_file(
        &sysroot.join("runtime").join("malloc.c"),
        &pp_cfg,
        OptLevel::O2,
    )
    .unwrap();

    assert!(
        asm.contains("dw ___heap_start"),
        "expected static relocation for heap_brk:\n{}",
        asm
    );
    assert!(
        !asm.contains("heap_init"),
        "malloc.c should not emit runtime heap_init:\n{}",
        asm
    );
}

#[test]
fn snapshot_unused_drw_and_dead_const_eliminated() {
    let (asm, _) = compile_str_to_asm(
        "drw_clean.c",
        r#"
        static const unsigned char spr[4] = { 0xff, 0xff, 0xff, 0xff };
        void draw_row(int n) {
            for (int i = 0; i < n; i++) {
                __c16_drw(i * 4, 10, spr);
            }
        }
        "#,
        None,
        PpConfig::default(),
        OptLevel::O2,
    )
    .unwrap();

    // Unused c16_drw return value must emit bare `drw`, NOT `jc` / `DrwSet`!
    assert!(asm.contains("drw "), "expected bare drw:\n{}", asm);
    assert!(!asm.contains("jc "), "unused drw must not emit DrwSet carry branch:\n{}", asm);
    // Must not spill constants onto stack in a simple loop
    assert!(!asm.contains("subi rf"), "simple draw_row loop should not spill:\n{}", asm);
}

#[test]
fn snapshot_dead_internal_funcs_pruned() {
    let (asm, _ir) = cc16::compile_str_to_asm(
        "dead_static.c",
        r#"
        static inline int unused_helper(int x) { return x * 3 + 7; }
        static inline int used_helper(int x) { return x + 1; }
        int main(void) { return used_helper(41); }
        "#,
        None,
        PpConfig::default(),
        OptLevel::O2,
    )
    .unwrap();

    assert!(
        !asm.contains("unused_helper"),
        "unused static inline function must be pruned:\n{}",
        asm
    );
    assert!(
        !asm.contains("used_helper"),
        "fully inlined static helper should also be pruned:\n{}",
        asm
    );
    assert!(asm.contains("_main:"), "expected _main:\n{}", asm);
}

#[test]
fn true_zero_byte_bss_and_gc_sections_and_map() {
    let id = SNAP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("cc16_ld16_{}_{}", std::process::id(), id));
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("bss_gc.c");
    let rom = dir.join("bss_gc.c16");
    let map = dir.join("bss_gc.map");
    fs::write(
        &src,
        r#"
#include <stdint.h>
uint8_t huge_bss[16384];
uint8_t unused_bss[8192];
int unused_extern_func(int x) { return x * 7 + unused_bss[0]; }
int main(void) {
    huge_bss[1234] = 42;
    return huge_bss[1234];
}
"#,
    )
    .unwrap();

    let opts = CliOptions {
        inputs: vec![src],
        output: Some(rom.clone()),
        map_path: Some(map.clone()),
        mode: CompileMode::Link,
        opt_level: OptLevel::O2,
        ..CliOptions::default()
    };
    run_driver(&opts).unwrap();
    let size = fs::metadata(&rom).unwrap().len();
    let map_text = fs::read_to_string(&map).unwrap();
    let _ = fs::remove_dir_all(&dir);

    // 16 KiB zero-initialized global must occupy 0 bytes in ROM!
    assert!(
        size < 128,
        "16 KiB .bss ROM must be tiny (got {} bytes):\n{}",
        size,
        map_text
    );
    assert!(map_text.contains("_huge_bss"), "{}", map_text);
    assert!(
        !map_text.contains("_unused_extern_func"),
        "ld16 --gc-sections should drop unreachable extern function:\n{}",
        map_text
    );
    assert!(
        !map_text.contains("_unused_bss"),
        "ld16 --gc-sections should drop unreachable .bss global:\n{}",
        map_text
    );
}

#[test]
fn ram_overflow_caught_by_ld16() {
    let id = SNAP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("cc16_ovf_{}_{}", std::process::id(), id));
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("ovf.c");
    let rom = dir.join("ovf.c16");
    fs::write(
        &src,
        r#"
#include <stdint.h>
uint8_t way_too_big[65000];
int main(void) { return way_too_big[0]; }
"#,
    )
    .unwrap();

    let opts = CliOptions {
        inputs: vec![src],
        output: Some(rom),
        mode: CompileMode::Link,
        opt_level: OptLevel::O2,
        ..CliOptions::default()
    };
    let err = run_driver(&opts).unwrap_err();
    let _ = fs::remove_dir_all(&dir);
    assert!(
        err.contains("RAM overflow") && err.contains("0xFDF0"),
        "expected RAM overflow diagnostic, got:\n{}",
        err
    );
}

#[test]
fn snapshot_v2_codegen_byte_ops_disp_setcc_cmov_divu_and_mmio() {
    let sysroot_inc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("sysroot")
        .join("include");
    let pp_cfg = PpConfig {
        sys_include_dirs: vec![sysroot_inc],
        ..PpConfig::default()
    };

    let (asm, _) = compile_str_to_asm(
        "v2_ops.c",
        r#"
#include <chip16.h>
typedef struct { int16_t x; int16_t y; uint8_t tag; int8_t delta; } Obj;
int read_fields(Obj *o) {
    o->tag = 7;
    return o->x + o->y + (int)o->tag + (int)o->delta;
}
int is_lt(int a, int b) { return a < b; }
int min2(int a, int b) { return (a < b) ? a : b; }
uint16_t udiv_rem(uint16_t a, uint16_t b) { return (a / b) + (a % 10u); }
int read_inputs(void) { return (int)c16_key() + (int)c16_mouse_wheel() + (int)c16_mouse_x() + (int)c16_pad1(); }
void runtime_v2_intrinsics(int w, int h, int c, int ch, int ms) {
    c16_spr(2, 4);
    c16_spr(w, h);
    c16_bgc(3);
    c16_bgc(c);
    c16_snc(1);
    c16_snc(ch);
    c16_snd0c();
    c16_snp(440, ms);
    c16_rect(10, 20, c);
}
"#,
        None,
        pp_cfg,
        OptLevel::O2,
    )
    .unwrap();

    // Native byte loads & stores + displacement folding
    assert!(asm.contains("stb "), "expected native stb:\n{}", asm);
    assert!(asm.contains("ldb "), "expected native ldb:\n{}", asm);
    assert!(asm.contains("ldbs "), "expected native ldbs:\n{}", asm);
    assert!(asm.contains(", 0x0002"), "expected folded struct displacement:\n{}", asm);
    assert!(!asm.contains("0xff00"), "byte store must not emit RMW 0xff00 mask:\n{}", asm);

    // Native set<cc> and cmov<cc>
    assert!(asm.contains("setl "), "expected native setl:\n{}", asm);
    assert!(asm.contains("cmov"), "expected native cmov for min2:\n{}", asm);

    // Native divu / remui (no runtime ___udiv16 / ___urem16 calls!)
    assert!(asm.contains("divu "), "expected native divu:\n{}", asm);
    assert!(asm.contains("remui "), "expected native remui:\n{}", asm);
    assert!(!asm.contains("___udiv16"), "should not call ___udiv16:\n{}", asm);
    assert!(!asm.contains("___urem16"), "should not call ___urem16:\n{}", asm);

    // Direct absolute MMIO loads
    assert!(asm.contains("ldb ") && asm.contains("0xfff4"), "expected direct ldb 0xfff4:\n{}", asm);
    assert!(asm.contains("ldbs ") && asm.contains("0xfffd"), "expected direct ldbs 0xfffd:\n{}", asm);
    assert!(asm.contains("ldm ") && asm.contains("0xfff8"), "expected direct ldm 0xfff8:\n{}", asm);
    assert!(asm.contains("ldm ") && asm.contains("0xfff0"), "expected direct ldm 0xfff0:\n{}", asm);

    // Constant vs runtime Fx intrinsics
    assert!(asm.contains("spr 0x0402"), "expected constant spr:\n{}", asm);
    assert!(asm.contains("spr r"), "expected runtime spr rx, ry:\n{}", asm);
    assert!(asm.contains("bgc 0x3"), "expected constant bgc:\n{}", asm);
    assert!(asm.contains("bgc r"), "expected runtime bgc rx:\n{}", asm);
    assert!(asm.contains("snc 1"), "expected constant snc:\n{}", asm);
    assert!(asm.contains("snc r"), "expected runtime snc rx:\n{}", asm);
    assert!(asm.contains("snd0c"), "expected snd0c:\n{}", asm);
    assert!(asm.contains("rect "), "expected rect:\n{}", asm);
}

