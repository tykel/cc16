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
