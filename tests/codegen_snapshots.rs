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

    // 16B header + 16B crt0 + 8B main (`ldi r0, 0x002a; ret`) = 40 bytes!
    // Must NOT pull in unused stdio/malloc/string!
    assert!(size <= 64, "trivial ROM should be tiny (got {} bytes)", size);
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

