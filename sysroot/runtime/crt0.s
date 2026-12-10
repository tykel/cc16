; cc16 Chip16 C Runtime Startup (crt0)
; Placed first at 0x0000 via section .text.entry so both .c16 and --raw behave identically.
; Hardware SP resets to 0xFDF0 per the Chip16 spec; pass --init-sp to emit `ldi sp, 0xfdf0`.

section .text.entry
    align 4
start __start

__start:
    ldi rf, 0xfdf0
    call _main
.halt:
    jmp .halt
