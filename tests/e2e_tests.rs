mod vm;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use cc16::cli::{CliOptions, CompileMode, OptLevel};
use cc16::driver::run_driver;
use vm::Chip16Vm;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn build_and_run(sources: &[(&str, &str)], opt: OptLevel) -> Chip16Vm {
    let id = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("cc16_e2e_{}_{}", std::process::id(), id));
    fs::create_dir_all(&dir).unwrap();

    let mut inputs = Vec::new();
    for (name, content) in sources {
        let p = dir.join(name);
        fs::write(&p, content).unwrap();
        inputs.push(p);
    }
    let out_rom = dir.join("out.c16");
    let opts = CliOptions {
        inputs,
        output: Some(out_rom.clone()),
        mode: CompileMode::Link,
        opt_level: opt,
        ..CliOptions::default()
    };
    let res = run_driver(&opts);
    if let Err(e) = res {
        let _ = fs::remove_dir_all(&dir);
        panic!("cc16 driver failed at {:?}:\n{}", opt, e);
    }
    let rom = fs::read(&out_rom).unwrap();
    let _ = fs::remove_dir_all(&dir);

    let mut vm = Chip16Vm::from_c16(&rom).unwrap();
    vm.run_until_halt(200_000)
        .unwrap_or_else(|e| panic!("VM execution failed at {:?}: {}", opt, e));
    // Verify BOTH stacks are completely balanced on return from main!
    assert_eq!(vm.sp, 0xFDF0, "hardware SP leaked at {:?}", opt);
    assert_eq!(vm.r[15], 0xFDF0, "software RF leaked at {:?}", opt);
    vm
}

/// Runs a C program across -O0, -O1, and -O2 and asserts identical R0 return value!
fn assert_return_all_opts(src: &str, expected: u16) {
    for opt in [OptLevel::O0, OptLevel::O1, OptLevel::O2] {
        let vm = build_and_run(&[("main.c", src)], opt);
        assert_eq!(
            vm.r[0], expected,
            "mismatch at {:?}: got {} (0x{:04x}), expected {} (0x{:04x})",
            opt, vm.r[0], vm.r[0], expected, expected
        );
    }
}

#[test]
fn e2e_arithmetic_signed_unsigned_div_rem() {
    assert_return_all_opts(
        r#"
#include <stdint.h>
int main(void) {
    uint16_t a = 65535u;
    uint16_t b = 3u;
    uint16_t q1 = a / b;          /* 21845 */
    uint16_t r1 = a % 10u;        /* 5 */
    uint16_t q2 = 0xFFFFu / 0x8000u; /* 1 */
    uint16_t r2 = 0xFFFFu % 0x8000u; /* 0x7FFF */
    int16_t sq = (-100) / 7;      /* -14 */
    int16_t sr = (-100) % 7;      /* -2 */
    if (q1 != 21845u) return 1;
    if (r1 != 5u) return 2;
    if (q2 != 1u) return 3;
    if (r2 != 0x7FFFu) return 4;
    if (sq != -14) return 5;
    if (sr != -2) return 6;
    return 42;
}
"#,
        42,
    );
}

#[test]
fn e2e_8bit_rmw_and_sign_extension() {
    assert_return_all_opts(
        r#"
#include <stdint.h>
int main(void) {
    uint8_t buf[6] = { 0x11, 0x22, 0x33, 0x44, 0x55, 0x66 };
    buf[1] = 0xAA;
    buf[2] = 0xBB;
    buf[5] = 0xFF;
    if (buf[0] != 0x11) return 1;
    if (buf[1] != 0xAA) return 2;
    if (buf[2] != 0xBB) return 3;
    if (buf[3] != 0x44) return 4;
    if (buf[4] != 0x55) return 5;
    if (buf[5] != 0xFF) return 6;

    int8_t neg = -5;
    int16_t wide = neg;
    if (wide != -5) return 7;
    uint8_t u = 250;
    if ((int16_t)u != 250) return 8;
    return 100;
}
"#,
        100,
    );
}

#[test]
fn e2e_structs_bitfields_sret_and_byval() {
    assert_return_all_opts(
        r#"
#include <stdint.h>
#include <stddef.h>

typedef struct {
    unsigned int a : 3;
    int b : 5;
    int : 0;
    int16_t x;
    int16_t y;
} Big;

static Big make_big(int16_t x, int16_t y) {
    Big r = { .a = 6, .b = -7, .x = x, .y = y };
    return r;
}

static int16_t consume_byval(Big b) {
    /* Mutating byval copy must NOT affect caller's struct! */
    b.x += 100;
    b.a = 1;
    return b.x + b.y + (int16_t)b.a + b.b;
}

int main(void) {
    Big v = make_big(10, 20);
    if (v.a != 6) return 1;
    if (v.b != -7) return 2;
    if (v.x != 10 || v.y != 20) return 3;
    int16_t res = consume_byval(v);
    if (res != (110 + 20 + 1 - 7)) return 4;
    /* Verify caller copy untouched */
    if (v.x != 10 || v.a != 6) return 5;
    return (uint16_t)(offsetof(Big, y) + 70);
}
"#,
        74,
    );
}

#[test]
fn e2e_recursion_func_ptrs_switch_jump_table() {
    assert_return_all_opts(
        r#"
static int fib(int n) {
    if (n <= 1) return n;
    return fib(n - 1) + fib(n - 2);
}

static int apply(int (*fn)(int), int v) {
    return fn(v);
}

static int classify(int k) {
    switch (k) {
        case 10: return 1;
        case 11: return 2;
        case 12: return 4;
        case 13: return 8;
        case 14: return 16;
        case 15: return 32;
        default: return 100;
    }
}

int main(void) {
    int f10 = apply(fib, 10); /* 55 */
    int s = classify(10) + classify(12) + classify(15) + classify(99); /* 1+4+32+100 = 137 */
    return f10 + s; /* 192 */
}
"#,
        192,
    );
}

#[test]
fn e2e_high_register_pressure_irc_spills() {
    assert_return_all_opts(
        r#"
static int bump(int x) { return x + 1; }

int main(void) {
    int x = bump(2); /* 3 */
    int a0 = x + 1,  a1 = x + 2,  a2 = x + 3,  a3 = x + 4;
    int a4 = x + 5,  a5 = x + 6,  a6 = x + 7,  a7 = x + 8;
    int a8 = x + 9,  a9 = x + 10, a10 = x + 11, a11 = x + 12;
    int a12 = x + 13, a13 = x + 14, a14 = x + 15, a15 = x + 16;
    int a16 = x + 17, a17 = x + 18, a18 = x + 19, a19 = x + 20;
    int t = bump(a0);
    return t + a0 + a1 + a2 + a3 + a4 + a5 + a6 + a7
         + a8 + a9 + a10 + a11 + a12 + a13 + a14 + a15
         + a16 + a17 + a18 + a19;
}
"#,
        // a0..a19 = 4..23 -> sum = 20 * 27 / 2 = 270; t = 5; total = 275
        275,
    );
}

#[test]
fn e2e_variadics_including_gt4_fixed_params() {
    assert_return_all_opts(
        r#"
#include <stdarg.h>

static int sum_small(int n, ...) {
    va_list ap;
    va_start(ap, n);
    int s = 0;
    for (int i = 0; i < n; i++) {
        s += va_arg(ap, int);
    }
    va_end(ap);
    return s;
}

/* 6 fixed params -> 2 overflow fixed params on stack BEFORE variadic args! */
static int sum_many_fixed(int a, int b, int c, int d, int e, int n, ...) {
    va_list ap;
    va_start(ap, n);
    int s = a + b + c + d + e;
    for (int i = 0; i < n; i++) {
        s += va_arg(ap, int);
    }
    va_end(ap);
    return s;
}

int main(void) {
    int r1 = sum_small(4, 10, 20, 30, 40);                 /* 100 */
    int r2 = sum_many_fixed(1, 2, 3, 4, 5, 3, 100, 200, 50); /* 15 + 350 = 365 */
    return r1 + r2; /* 465 */
}
"#,
        465,
    );
}

#[test]
fn e2e_mini_libc_snprintf_string_ctype_malloc() {
    assert_return_all_opts(
        r#"
#include <stdio.h>
#include <string.h>
#include <ctype.h>
#include <stdlib.h>
#include <stdint.h>

int main(void) {
    char buf[64];
    int n = snprintf(buf, sizeof(buf), "v=%d u=%u hex=%04X s=%-4s %%", -42, 40000u, 0x2au, "hi");
    if (strcmp(buf, "v=-42 u=40000 hex=002A s=hi   %") != 0) return 1;
    if (n != (int)strlen(buf)) return 2;

    /* Overlapping memmove test */
    char mv[10] = "abcdef";
    memmove(mv + 2, mv, 4);
    if (strcmp(mv, "ababcd") != 0) return 3;

    /* ctype & atoi */
    if (!isdigit('7') || tolower('Q') != 'q' || atoi("  -123") != -123) return 4;

    /* malloc / free / coalescing / calloc / realloc */
    int16_t *p1 = (int16_t *)malloc(16);
    int16_t *p2 = (int16_t *)malloc(16);
    if (!p1 || !p2) return 5;
    p1[0] = 111;
    p1[7] = 222;
    p2[0] = 333;
    free(p1);
    free(p2);
    /* Coalesced block should fit 28 bytes cleanly */
    uint8_t *p3 = (uint8_t *)calloc(28, 1);
    if (!p3 || p3[0] != 0 || p3[27] != 0) return 6;
    p3[0] = 77;
    uint8_t *p4 = (uint8_t *)realloc(p3, 40);
    if (!p4 || p4[0] != 77) return 7;
    free(p4);

    return 777;
}
"#,
        777,
    );
}

#[test]
fn e2e_multi_file_c_and_asm_linking() {
    let a_c = r#"
extern int add_mul(int x, int y);
extern int asm_double(int x);
int main(void) {
    return asm_double(add_mul(6, 7)); /* 2 * (6*7 + 1) = 86 */
}
"#;
    let b_c = r#"
int add_mul(int x, int y) {
    return x * y + 1;
}
"#;
    let c_s = r#"
_asm_double:
    shl r0, 1
    ret
"#;
    for opt in [OptLevel::O0, OptLevel::O1, OptLevel::O2] {
        let vm = build_and_run(&[("main.c", a_c), ("math.c", b_c), ("helper.s", c_s)], opt);
        assert_eq!(vm.r[0], 86, "multi-file link failed at {:?}", opt);
    }
}

#[test]
fn e2e_init_sp_recovers_from_dirty_sp() {
    let id = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("cc16_init_sp_e2e_{}_{}", std::process::id(), id));
    fs::create_dir_all(&dir).unwrap();
    let src = dir.join("main.c");
    let rom_path = dir.join("out.c16");
    fs::write(
        &src,
        "int helper(int x) { return x * 3; }\nint main(void) { return helper(14); }\n",
    )
    .unwrap();

    run_driver(&CliOptions {
        inputs: vec![src],
        output: Some(rom_path.clone()),
        mode: CompileMode::Link,
        opt_level: OptLevel::O2,
        init_sp: true,
        ..CliOptions::default()
    })
    .unwrap();
    let rom = fs::read(&rom_path).unwrap();
    let _ = fs::remove_dir_all(&dir);

    let mut vm = Chip16Vm::from_c16(&rom).unwrap();
    vm.sp = 0x1234; // Simulate soft-reset or non-compliant VM SP state
    vm.run_until_halt(200_000).unwrap();
    assert_eq!(vm.r[0], 42);
    assert_eq!(vm.sp, 0xFDF0);
    assert_eq!(vm.r[15], 0xFDF0);
}

#[test]
fn e2e_drw_collision_flag_intrinsic() {
    assert_return_all_opts(
        r#"
#include <chip16.h>
static const uint8_t dot[2] = { 0xFF, 0xFF };
int main(void) {
    c16_cls();
    c16_spr(1, 2);
    bool h1 = c16_drw(10, 10, dot); /* no overlap -> 0 */
    bool h2 = c16_drw(10, 10, dot); /* overlap -> 1 */
    bool h3 = c16_drw(50, 50, dot); /* no overlap -> 0 */
    return (h1 ? 1 : 0) + (h2 ? 10 : 0) + (h3 ? 100 : 0);
}
"#,
        10,
    );
}

#[test]
fn e2e_v2_rect_runtime_intrinsics_and_audio() {
    let src = r#"
#include <chip16.h>
static volatile uint16_t vw = 3;
static volatile uint16_t vh = 4;
static volatile uint16_t vcol = 6;
static volatile uint16_t vbg = 9;
static volatile uint16_t vch = 2;
static volatile uint16_t vms = 180;
static volatile uint16_t vad = 0x34;
static volatile uint16_t vvtsr = 0xe173;
static volatile uint16_t vfh = 1;
static volatile uint16_t vfv = 1;

int main(void) {
    c16_cls();
    c16_bgc(vbg);
    c16_spr(vw, vh);         /* 6px x 4px */
    c16_flip(vfh, vfv);      /* hflip=1, vflip=1 */

    bool r1 = c16_rect(20, 30, vcol); /* no overlap -> 0 */
    bool r2 = c16_rect(22, 31, 12);   /* overlap -> 1 */
    bool r3 = c16_rect(20, 30, 0);    /* erase FG to 0, still overlaps -> 1 */
    bool r4 = c16_rect(20, 30, 5);    /* now clean at (20,30)..(25,33) -> wait (22..25,31..33) was erased! -> 0 */

    /* Audio: start ch0, switch to runtime ch2, play & configure, then snd0c stops ch2 only */
    c16_snc(0);
    c16_snd2(90);
    c16_snc(vch);
    c16_sng(vad, vvtsr);
    c16_snp(660, vms);
    c16_snd0c();

    uint16_t rv = c16_rnd(vw + 5);
    if (rv > 8u) return 999;

    return (r1 ? 1 : 0) + (r2 ? 10 : 0) + (r3 ? 100 : 0) + (r4 ? 1000 : 0);
}
"#;
    for opt in [OptLevel::O0, OptLevel::O1, OptLevel::O2] {
        let vm = build_and_run(&[("main.c", src)], opt);
        assert_eq!(vm.r[0], 110, "rect collision mismatch at {:?}", opt);
        assert_eq!(vm.bgc, 9);
        assert_eq!(vm.sw, 3);
        assert_eq!(vm.sh, 4);
        assert!(vm.hflip && vm.vflip);
        // (20, 30) should be 5 (drawn by r4); (26, 31) should be 12 (from r2, outside r3/r4)
        assert_eq!(vm.fg[30 * 320 + 20], 5);
        assert_eq!(vm.fg[31 * 320 + 26], 12);
        // ch0 still playing 1000Hz, ch2 stopped by snd0c with sng/snp recorded
        assert_eq!(vm.snd_channel, 2);
        assert!(vm.snd_playing[0]);
        assert_eq!(vm.snd_freq[0], 1000);
        assert!(!vm.snd_playing[2]);
        assert_eq!(vm.snd_freq[2], 660);
        assert_eq!(vm.snd_dur[2], 180);
        assert_eq!(vm.snd_ad[2], 0x34);
        assert_eq!(vm.snd_vtsr[2], 0xe173);
    }
}

#[test]
fn e2e_v2_mmio_ports_and_cmov_setcc() {
    let src = r#"
#include <chip16.h>
static int min_i(int a, int b) { return (a < b) ? a : b; }
static int max_i(int a, int b) { return (a > b) ? a : b; }
int main(void) {
    /* Simulate VBLANK-latched MMIO values by writing directly to 0xFFF0..0xFFFD */
    *(volatile uint16_t *)0xFFF0u = C16_BTN_UP | C16_BTN_A;
    *(volatile uint16_t *)0xFFF2u = C16_BTN_START;
    *(volatile uint8_t  *)0xFFF4u = 0x04u; /* HID 'A' */
    *(volatile uint8_t  *)0xFFF5u = 0x05u; /* HID 'B' */
    *(volatile uint8_t  *)0xFFF6u = 0x2Cu; /* HID Space */
    *(volatile uint8_t  *)0xFFF7u = C16_MOD_SHIFT | C16_MOD_META;
    *(volatile uint16_t *)0xFFF8u = 319u;
    *(volatile uint16_t *)0xFFFAu = 239u;
    *(volatile uint8_t  *)0xFFFCu = C16_MOUSE_LEFT | C16_MOUSE_MIDDLE;
    *(volatile int8_t   *)0xFFFDu = -3;

    if (c16_pad1() != (C16_BTN_UP | C16_BTN_A)) return 1;
    if (c16_pad2() != C16_BTN_START) return 2;
    if (c16_key() != 0x04u || c16_key0() != 0x04u) return 3;
    if (c16_key1() != 0x05u || c16_key2() != 0x2Cu) return 4;
    if (c16_key_slot(0) != 0x04u || c16_key_slot(2) != 0x2Cu || c16_key_slot(3) != 0u) return 5;
    if (c16_key_mods() != (C16_MOD_SHIFT | C16_MOD_META)) return 6;
    if (c16_mouse_x() != 319u || c16_mouse_y() != 239u) return 7;
    if (c16_mouse_buttons() != (C16_MOUSE_LEFT | C16_MOUSE_MIDDLE)) return 8;
    if (c16_mouse_wheel() != -3) return 9;

    int mn = min_i((int)c16_mouse_wheel(), (int)c16_mouse_y());
    int mx = max_i((int)c16_mouse_wheel(), (int)c16_mouse_x());
    int eq = (mn == -3) + (mx == 319);
    return (uint16_t)(eq * 100 + mx + mn); /* 200 + 319 - 3 = 516 */
}
"#;
    assert_return_all_opts(src, 516);
}

#[test]
fn e2e_peephole_preserves_flags_for_bool_arg_after_setcond() {
    // Regression: peephole must not drop `andi rX, 0x00ff` after `setz rX`
    // when a subsequent `setnz`/`jnz` relies on the Z flag produced by `andi`.
    let src = r#"
#include <stdbool.h>
#include <stdint.h>

static uint16_t check_zero(uint16_t x, bool is_zero) {
    return is_zero ? (uint16_t)(x + 100u) : x;
}

int main(void) {
    uint16_t sum = 0u;
    uint8_t i;
    for (i = 0u; i <= 5u; i++) {
        sum = (uint16_t)(sum + check_zero((uint16_t)i, i == 0u));
    }
    /* i=0 -> 100, i=1..5 -> 1+2+3+4+5 = 15, total = 115 */
    return (int)sum;
}
"#;
    assert_return_all_opts(src, 115);
}

#[test]
fn e2e_sccp_constant_branch_and_nested_licm() {
    let src = r#"
static int pick_a(int a, int b) {
    int k = 1;
    int x = b;
    if (k) {
        x = a;
    }
    return x;
}

static int pick_switch(int a, int b) {
    int k = 2;
    int x = b;
    switch (k) {
        case 1: x = 999; break;
        case 2: x = a; break;
        default: break;
    }
    return x;
}

static int nested_licm(int n, int m, int c) {
    int sum = 0;
    for (int i = 0; i < n; i++) {
        int t = 0;
        for (int j = 0; j < m; j++) {
            t = i * c;
            sum += t;
        }
        sum += t + 5;
    }
    return sum;
}

int main(void) {
    int r1 = pick_a(11, 99);
    int r2 = pick_switch(22, 88);
    /* i=0: 0*3*3 + (0+5)=5; i=1: 3*3 + (3+5)=17; i=2: 6*3 + (6+5)=29 -> sum=51 */
    int r3 = nested_licm(3, 3, 3);
    return r1 + r2 + r3; /* 11 + 22 + 51 = 84 */
}
"#;
    assert_return_all_opts(src, 84);
}

#[test]
fn e2e_examples_compile_and_link_all_opt_levels() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ex in ["hello_sprite.c", "pong.c"] {
        let src = manifest.join("examples").join(ex);
        for opt in [OptLevel::O0, OptLevel::O1, OptLevel::O2] {
            let id = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let out = std::env::temp_dir().join(format!("cc16_ex_{}_{}.c16", id, ex));
            let opts = CliOptions {
                inputs: vec![src.clone()],
                output: Some(out.clone()),
                mode: CompileMode::Link,
                opt_level: opt,
                ..CliOptions::default()
            };
            let res = run_driver(&opts);
            let rom_len = fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
            let _ = fs::remove_file(&out);
            assert!(
                res.is_ok(),
                "example '{}' failed at {:?}: {:?}",
                ex,
                opt,
                res.err()
            );
            assert!(rom_len > 16, "example '{}' produced empty ROM", ex);
        }
    }
}
