; cc16 Chip16 C Runtime Startup (crt0, with explicit SP initialization via --init-sp)
; Placed first at 0x0000 via section .text.entry so both .c16 and --raw behave identically.

section .text.entry
    align 4
start __start

__start:
    ldi sp, 0xfdf0
    ldi rf, 0xfdf0
    call _main
.halt:
    jmp .halt
