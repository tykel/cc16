; cc16 Chip16 C Runtime Startup (crt0)
; Placed first at 0x0000 so both .c16 (via start __start) and --raw behave identically.

start __start

__start:
    ldi sp, 0xfdf0
    ldi rf, 0xfdf0
    call _main
.halt:
    jmp .halt
