//! Spec conformance tests for the integrated Chip16 VM oracle against
//! `chip16.wiki/Instructions.md` (flags, signed/unsigned ops, shifts, DRW, stack).
mod vm;

use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use cc16::cli::discover_as16;
use vm::Chip16Vm;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn run_asm(asm: &str) -> Chip16Vm {
    let as16 = discover_as16(None).unwrap();
    let id = SEQ.fetch_add(1, Ordering::Relaxed);
    let s_path = std::env::temp_dir().join(format!("cc16_vmc_{}_{}.s", std::process::id(), id));
    let o_path = std::env::temp_dir().join(format!("cc16_vmc_{}_{}.o16", std::process::id(), id));
    let c16_path =
        std::env::temp_dir().join(format!("cc16_vmc_{}_{}.c16", std::process::id(), id));
    fs::write(&s_path, asm).unwrap();
    let out_c = Command::new(&as16)
        .args(["-c", "-o", o_path.to_str().unwrap(), s_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out_c.status.success(),
        "as16 -c failed: {}{}",
        String::from_utf8_lossy(&out_c.stdout),
        String::from_utf8_lossy(&out_c.stderr)
    );
    let out = Command::new(&as16)
        .args(["-o", c16_path.to_str().unwrap(), o_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "as16 link failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let rom = fs::read(&c16_path).unwrap();
    let _ = fs::remove_file(&s_path);
    let _ = fs::remove_file(&o_path);
    let _ = fs::remove_file(&c16_path);

    let mut vm = Chip16Vm::from_c16(&rom).unwrap();
    vm.run_until_halt(10_000).unwrap();
    vm
}

#[test]
fn vm_add_sub_cmp_flags_and_signed_unsigned_branches() {
    let vm = run_asm(
        r#"
    ldi r0, 0x7fff
    addi r0, 1         ; 0x8000: O=1, N=1, C=0, Z=0
    jo .ok1
    ldi rf, 1
    jmp .halt
.ok1:
    ldi r1, 0xffff     ; -1 signed, 65535 unsigned
    ldi r2, 1
    cmp r1, r2
    ja .ok2            ; unsigned: 65535 > 1
    ldi rf, 2
    jmp .halt
.ok2:
    cmp r1, r2
    jl .ok3            ; signed: -1 < 1
    ldi rf, 3
    jmp .halt
.ok3:
    ldi r3, 10
    ldi r4, 10
    jme r3, r4, .ok4
    ldi rf, 4
    jmp .halt
.ok4:
    ldi r0, 0x1234
.halt:
    jmp .halt
"#,
    );
    assert_eq!(vm.r[0], 0x1234);
    assert_eq!(vm.r[15], 0);
}

#[test]
fn vm_div_rem_mod_and_shifts() {
    let vm = run_asm(
        r#"
    ldi r0, -17
    ldi r1, 5
    div r0, r1, r2     ; r2 = -3 (0xfffd)
    rem r0, r1, r3     ; r3 = -2 (0xfffe)
    mod r0, r1, r4     ; r4 = 3
    ldi r5, 0x8004
    mov r6, r5
    shr r5, 2          ; logical: 0x2001
    sar r6, 2          ; arithmetic: 0xe001
    ldi r7, 0x0012
    shl r7, 4          ; 0x0120
.halt:
    jmp .halt
"#,
    );
    assert_eq!(vm.r[2] as i16, -3);
    assert_eq!(vm.r[3] as i16, -2);
    assert_eq!(vm.r[4] as i16, 3);
    assert_eq!(vm.r[5], 0x2001);
    assert_eq!(vm.r[6], 0xe001);
    assert_eq!(vm.r[7], 0x0120);
}

#[test]
fn vm_stack_push_pop_call_ret_and_drw_carry() {
    let vm = run_asm(
        r#"
    ldi sp, 0xfdf0
    ldi r0, 0xabcd
    push r0
    ldi r0, 0
    pop r1
    call .sub
    cls
    spr 0x0101
    ldi r2, 10
    ldi r3, 10
    ldi r4, .pix
    drw r2, r3, r4
    jc .fail
    drw r2, r3, r4
    jnc .fail
    ldi r0, 0x5555
    jmp .halt
.fail:
    ldi r0, 0xeeee
.halt:
    jmp .halt
.sub:
    addi r1, 1
    ret
.pix:
    db 0xff, 0x00, 0x00, 0x00
"#,
    );
    assert_eq!(vm.r[0], 0x5555);
    assert_eq!(vm.r[1], 0xabce);
    assert_eq!(vm.sp, 0xfdf0);
}

#[test]
fn vm_v2_byte_loads_stores_and_displacements() {
    let vm = run_asm(
        r#"
    ldi r0, .buf
    ; Write 16-bit word at base + 2 via 3-op stm
    ldi r1, 0x807f
    stm r1, r0, 2
    ; Read back with 3-op ldm, ldb, ldbs
    ldm r2, r0, 2        ; 0x807f
    ldb r3, r0, 2        ; 0x007f
    ldbs r4, r0, 2       ; 0x007f
    ldb r5, r0, 3        ; 0x0080
    ldbs r6, r0, 3       ; 0xff80 (-128)
    ; Byte store to offset 2 must preserve byte 3 (0x80)
    ldi r7, 0x12fe
    stb r7, r0, 2        ; writes 0xfe only
    ldm r8, r0, 2        ; 0x80fe
    ; Direct-address ldb/ldbs/stb
    ldi r9, 0x00a5
    stb r9, .single
    ldb ra, .single      ; 0x00a5
    ldbs rb, .single     ; 0xffa5
    ; Address wrap modulo 65536: 0xFFFF + 1 -> 0x0000
    ldi rc, 0xffff
    ldi rd, 0x5a
    stb rd, rc, 0        ; mem[0xFFFF] = 0x5a
    ldb re, rc, 0        ; 0x005a
.halt:
    jmp .halt
.buf:
    db 0x11, 0x22, 0x33, 0x44
.single:
    db 0x00, 0x99, 0x00, 0x00
"#,
    );
    assert_eq!(vm.r[2], 0x807f);
    assert_eq!(vm.r[3], 0x007f);
    assert_eq!(vm.r[4], 0x007f);
    assert_eq!(vm.r[5], 0x0080);
    assert_eq!(vm.r[6], 0xff80);
    assert_eq!(vm.r[8], 0x80fe);
    assert_eq!(vm.r[10], 0x00a5);
    assert_eq!(vm.r[11], 0xffa5);
    assert_eq!(vm.r[14], 0x005a);
}

#[test]
fn vm_v2_setx_and_cmovx() {
    let vm = run_asm(
        r#"
    ldi r0, 0xffff     ; -1 signed, 65535 unsigned
    ldi r1, 1
    cmp r0, r1         ; C=0, Z=0, O=0, N=1 -> unsigned A, signed L
    setz r2            ; 0
    setnz r3           ; 1
    seta r4            ; 1
    setb r5            ; 0
    setl r6            ; 1
    setg r7            ; 0
    ; Test cmov preserving flags (still A & L!)
    ldi r8, 0x1111
    ldi r9, 0x2222
    cmovg r8, r9       ; not taken -> r8 = 0x1111
    cmovl r8, r9       ; taken -> r8 = 0x2222
    ldi ra, 0x3333
    cmova ra, r1       ; taken (flags still intact!) -> ra = 1
    cmp r1, r1         ; Z=1
    setz rb            ; 1
    setle rc           ; 1
    setbe rd           ; 1
.halt:
    jmp .halt
"#,
    );
    assert_eq!(vm.r[2], 0);
    assert_eq!(vm.r[3], 1);
    assert_eq!(vm.r[4], 1);
    assert_eq!(vm.r[5], 0);
    assert_eq!(vm.r[6], 1);
    assert_eq!(vm.r[7], 0);
    assert_eq!(vm.r[8], 0x2222);
    assert_eq!(vm.r[10], 1);
    assert_eq!(vm.r[11], 1);
    assert_eq!(vm.r[12], 1);
    assert_eq!(vm.r[13], 1);
}

#[test]
fn vm_v2_sp_ops_and_addsp() {
    let vm = run_asm(
        r#"
    ldi sp, 0xfdf0
    mov r0, sp         ; 0xfdf0
    addi r0, 4
    mov sp, r0         ; sp = 0xfdf4
    ldi r1, 0x81ab
    stm r1, sp, 2      ; [0xfdf6] = 0x81ab
    ldm r2, sp, 2      ; 0x81ab
    ldb r3, sp, 3      ; 0x0081
    ldbs r4, sp, 3     ; 0xff81
    ldi r5, 0x00cc
    stb r5, sp, 2      ; [0xfdf6]8 = 0xcc, [0xfdf7]8 = 0x81
    ldm r6, sp, 2      ; 0x81cc
    ; Set O=1, N=1 before addsp to verify addsp preserves O and N!
    ldi r7, 0x7fff
    addi r7, 1         ; O=1, N=1, C=0, Z=0
    ldi sp, 0xfff0
    addsp 0x0010       ; sp = 0x0000 -> C=1, Z=1, O preserved (1), N preserved (1)
    setc r8
    setz r9
    seto ra
    setn rb
    mov rc, sp
.halt:
    jmp .halt
"#,
    );
    assert_eq!(vm.r[2], 0x81ab);
    assert_eq!(vm.r[3], 0x0081);
    assert_eq!(vm.r[4], 0xff81);
    assert_eq!(vm.r[6], 0x81cc);
    assert_eq!(vm.r[8], 1);
    assert_eq!(vm.r[9], 1);
    assert_eq!(vm.r[10], 1);
    assert_eq!(vm.r[11], 1);
    assert_eq!(vm.r[12], 0x0000);
}

#[test]
fn vm_v2_adc_sbb_muls_mulu() {
    let vm = run_asm(
        r#"
    ; 32-bit addition: 0x0001_FFFF + 0x0002_0001 = 0x0004_0000
    ldi r0, 0xffff
    ldi r1, 0x0001
    ldi r2, 0x0001
    ldi r3, 0x0002
    add r0, r1         ; r0 = 0x0000, C=1
    adc r2, r3, r4     ; r4 = 1 + 2 + 1 = 4, C=0
    ; Exact 3-term signed overflow on ADCI: 0x7FFF + 0 + C=1 -> 0x8000 (O=1, N=1, C=0)
    ldi r5, 0xffff
    addi r5, 1         ; C=1
    ldi r6, 0x7fff
    adci r6, 0         ; r6 = 0x8000, O=1
    seto r7
    ; 32-bit subtraction: 0x0005_0000 - 0x0001_0001 = 0x0003_FFFF
    ldi r8, 0x0000
    ldi r9, 0x0001
    sub r8, r9         ; r8 = 0xffff, C=1 (borrow)
    ldi ra, 0x0005
    sbbi ra, 1         ; ra = 5 - 1 - 1 = 3, C=0
    ; MULS: -20000 * 30000 = -600000000 = 0xDC3C_BA00
    ldi rb, -20000
    ldi rc, 30000
    muls rb, rc, rd, re ; rd = 0xdc3c (hi), re = 0xba00 (lo), C=1, Z=0, N=1
.halt:
    jmp .halt
"#,
    );
    assert_eq!(vm.r[0], 0x0000);
    assert_eq!(vm.r[4], 0x0004);
    assert_eq!(vm.r[6], 0x8000);
    assert_eq!(vm.r[7], 1);
    assert_eq!(vm.r[8], 0xffff);
    assert_eq!(vm.r[10], 3);
    assert_eq!(vm.r[13], 0xdc3c);
    assert_eq!(vm.r[14], 0xba00);
    assert!(vm.flags.c);
    assert!(!vm.flags.z);
    assert!(vm.flags.n);

    // MULU + aliasing & RH == RL write order (RL then RH -> high word wins)
    let vm2 = run_asm(
        r#"
    ldi r0, 0xffff
    ldi r1, 0xffff
    mulu r0, r1, r2, r3 ; 0xFFFE_0001 -> r2=0xfffe, r3=0x0001, C=1, Z=0, N=1
    setc r4
    setz r5
    setn r6
    ; Alias test: RH == RL == r7 -> leaves high word (0xfffe) in r7
    mulu r0, r1, r7, r7
    ; Zero product -> Z=1, C=0, N=0
    ldi r8, 0
    mulu r0, r8, r9, ra
    setc rb
    setz rc
    setn rd
.halt:
    jmp .halt
"#,
    );
    assert_eq!(vm2.r[2], 0xfffe);
    assert_eq!(vm2.r[3], 0x0001);
    assert_eq!(vm2.r[4], 1);
    assert_eq!(vm2.r[5], 0);
    assert_eq!(vm2.r[6], 1);
    assert_eq!(vm2.r[7], 0xfffe);
    assert_eq!(vm2.r[9], 0);
    assert_eq!(vm2.r[10], 0);
    assert_eq!(vm2.r[11], 0);
    assert_eq!(vm2.r[12], 1);
    assert_eq!(vm2.r[13], 0);
}

#[test]
fn vm_v2_divu_remu_divrs_divru_and_overflow() {
    let vm = run_asm(
        r#"
    ldi r0, 0xffff     ; 65535
    ldi r1, 10
    divu r0, r1, r2    ; 6553 (C=1 since rem=5)
    setc r3
    remu r0, r1, r4    ; 5
    mov r5, r0
    divui r5, 3        ; 21845 (C=0 since rem=0)
    setc r6
    mov r7, r0
    remui r7, 100      ; 35
    ; DIVRU 4-op (writes RR then RQ)
    divru r0, r1, r8, r9 ; r8=6553, r9=5
    ; DIVRS signed -32768 / -1 wraps to -32768 rem 0 (C=0, Z=0, N=1)
    ldi ra, 0x8000
    ldi rb, 0xffff
    divrs ra, rb, rc, rd ; rc=0x8000, rd=0, C=0, N=1
    setc re
    setn rf
.halt:
    jmp .halt
"#,
    );
    assert_eq!(vm.r[2], 6553);
    assert_eq!(vm.r[3], 1);
    assert_eq!(vm.r[4], 5);
    assert_eq!(vm.r[5], 21845);
    assert_eq!(vm.r[6], 0);
    assert_eq!(vm.r[7], 35);
    assert_eq!(vm.r[8], 6553);
    assert_eq!(vm.r[9], 5);
    assert_eq!(vm.r[12], 0x8000);
    assert_eq!(vm.r[13], 0);
    assert_eq!(vm.r[14], 0);
    assert_eq!(vm.r[15], 1);
}

#[test]
fn vm_v2_fx_video_audio_rng_and_rgb_pal() {
    let vm = run_asm(
        r#"
    cls
    ; Load canonical R, G, B palette
    pal .pal
    ; Runtime SPR (width=2 bytes = 4px, height=3px)
    ldi r0, 2
    ldi r1, 3
    spr r0, r1
    ; Runtime BGC = 5
    ldi r2, 5
    bgc r2
    ; Runtime FLIP = 0b10 (hflip=1, vflip=0)
    ldi r3, 2
    flip r3
    ; RECT at (10, 20) color 9 -> no overlap (C=0)
    ldi r4, 10
    ldi r5, 20
    ldi r6, 9
    rect r4, r5, r6
    setc r7            ; 0
    ; RECT overlapping at (12, 21) color 7 -> overlap (C=1)
    ldi r8, 12
    ldi r9, 21
    ldi ra, 7
    rect r8, r9, ra
    setc rb            ; 1
    ; RECT color 0 erases FG back to 0 and still reports C=1!
    ldi rc, 0
    rect r4, r5, rc
    setc rd            ; 1
    ; Runtime RND in [0, 7]
    ldi re, 7
    rnd rf, re
    ; Audio: play on ch0 and ch1, then SND0C stops ch1 only!
    snc 0
    snd1 100
    ldi r0, 1
    snc r0
    ldi r1, 440
    ldi r2, 250
    snp r1, r2
    ldi r3, 0x12
    ldi r4, 0xf284
    sng r3, r4
    snd0c
.halt:
    jmp .halt
.pal:
    db 0x11, 0x22, 0x33, 0xaa, 0xbb, 0xcc
    db 0,0,0, 0,0,0, 0,0,0, 0,0,0, 0,0,0, 0,0,0
    db 0,0,0, 0,0,0, 0,0,0, 0,0,0, 0,0,0, 0,0,0
    db 0,0,0, 0,0,0
"#,
    );
    assert_eq!(vm.palette[0], [0x11, 0x22, 0x33]);
    assert_eq!(vm.palette[1], [0xaa, 0xbb, 0xcc]);
    assert_eq!(vm.sw, 2);
    assert_eq!(vm.sh, 3);
    assert_eq!(vm.bgc, 5);
    assert!(vm.hflip);
    assert!(!vm.vflip);
    assert_eq!(vm.r[7], 0);
    assert_eq!(vm.r[11], 1);
    assert_eq!(vm.r[13], 1);
    assert!(vm.r[15] <= 7);
    // Pixel (10, 20) was erased back to 0; pixel (14, 21) (from second rect) is 7!
    assert_eq!(vm.fg[20 * 320 + 10], 0);
    assert_eq!(vm.fg[21 * 320 + 14], 7);
    // Audio: ch0 still playing 500Hz, ch1 stopped by snd0c (with sng/snp state recorded)
    assert_eq!(vm.snd_channel, 1);
    assert!(vm.snd_playing[0]);
    assert_eq!(vm.snd_freq[0], 500);
    assert!(!vm.snd_playing[1]);
    assert_eq!(vm.snd_freq[1], 440);
    assert_eq!(vm.snd_dur[1], 250);
    assert_eq!(vm.snd_ad[1], 0x12);
    assert_eq!(vm.snd_vtsr[1], 0xf284);
}
