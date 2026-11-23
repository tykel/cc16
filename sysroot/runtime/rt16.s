; cc16 Chip16 low-level runtime helpers
; ABI: r0..r3 args, r0 return, r0..r7 caller-saved, r8..re callee-saved, rf invariant SWSP.
; Each helper lives in its own `.text.<name>` subsection for ld16 --gc-sections.

; Unsigned 16-bit division: r0 = r0 / r1, r2 = r0 % r1
section .text.___udiv16
    align 4
___udiv16:
    ldi r2, 0x0000
    ldi r3, 0x0000
    cmpi r1, 0x0000
    jz .udiv_done
    ldi r4, 16
.udiv_loop:
    shl r2, 1
    mov r5, r0
    shr r5, 15
    or r2, r5
    shl r0, 1
    shl r3, 1
    cmp r2, r1
    jb .udiv_skip
    sub r2, r1
    ori r3, 0x0001
.udiv_skip:
    subi r4, 1
    jnz .udiv_loop
.udiv_done:
    mov r0, r3
    ret

; Unsigned 16-bit remainder: r0 = r0 % r1
section .text.___urem16
    align 4
___urem16:
    call ___udiv16
    mov r0, r2
    ret

; Return current software stack pointer (RF)
section .text.___c16_get_sp
    align 4
___c16_get_sp:
    mov r0, rf
    ret

; void *memcpy(void *dst, const void *src, size_t n)
; r0 = dst (preserved for return), r1 = src, r2 = n
section .text._memcpy
    align 4
_memcpy:
___memcpy:
    mov r3, r0
    cmpi r2, 0x0000
    jz .memcpy_done
.memcpy_word:
    cmpi r2, 2
    jb .memcpy_tail
    ldm r4, r1
    stm r4, r3
    addi r1, 2
    addi r3, 2
    subi r2, 2
    jnz .memcpy_word
    ret
.memcpy_tail:
    ldm r4, r1
    andi r4, 0x00ff
    ldm r5, r3
    andi r5, 0xff00
    or r5, r4
    stm r5, r3
.memcpy_done:
    ret

; void *memset(void *dst, int c, size_t n)
; r0 = dst, r1 = byte value, r2 = n
section .text._memset
    align 4
_memset:
___memset:
    mov r3, r0
    cmpi r2, 0x0000
    jz .memset_done
    andi r1, 0x00ff
    mov r4, r1
    shl r4, 8
    or r4, r1
.memset_word:
    cmpi r2, 2
    jb .memset_tail
    stm r4, r3
    addi r3, 2
    subi r2, 2
    jnz .memset_word
    ret
.memset_tail:
    ldm r5, r3
    andi r5, 0xff00
    or r5, r1
    stm r5, r3
.memset_done:
    ret

; void *memmove(void *dst, const void *src, size_t n)
; Handles overlapping forward and backward copies safely.
section .text._memmove
    align 4
_memmove:
___memmove:
    cmpi r2, 0x0000
    jz .memmove_done
    cmp r0, r1
    jz .memmove_done
    jb _memcpy
    ; Check if dst < src + n (overlap requiring backward copy)
    add r1, r2, r3
    cmp r0, r3
    jae _memcpy
    ; Copy backward byte-by-byte
    add r0, r2, r3
    add r1, r2, r4
.memmove_bwd:
    subi r3, 1
    subi r4, 1
    ldm r5, r4
    andi r5, 0x00ff
    ldm r6, r3
    andi r6, 0xff00
    or r6, r5
    stm r6, r3
    subi r2, 1
    jnz .memmove_bwd
.memmove_done:
    ret
