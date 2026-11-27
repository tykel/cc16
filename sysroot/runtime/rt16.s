; cc16 Chip16 v2.0 low-level runtime helpers
; ABI: r0..r3 args, r0 return, r0..r7 caller-saved, r8..re callee-saved, rf invariant SWSP.
; Each helper lives in its own `.text.<name>` subsection for ld16 --gc-sections.

; Unsigned 16-bit division (compatibility wrapper): r0 = r0 / r1, r2 = r0 % r1
section .text.___udiv16
    align 4
___udiv16:
    cmpi r1, 0x0000
    jz .udiv_zero
    divru r0, r1, r0, r2
    ret
.udiv_zero:
    ldi r0, 0x0000
    ldi r2, 0x0000
    ret

; Unsigned 16-bit remainder (compatibility wrapper): r0 = r0 % r1
section .text.___urem16
    align 4
___urem16:
    cmpi r1, 0x0000
    jz .urem_zero
    remu r0, r1
    ret
.urem_zero:
    ldi r0, 0x0000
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
    ldb r4, r1
    stb r4, r3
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
    stb r1, r3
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
    ; Copy backward byte-by-byte using v2.0 ldb/stb
    add r0, r2, r3
    add r1, r2, r4
.memmove_bwd:
    subi r3, 1
    subi r4, 1
    ldb r5, r4
    stb r5, r3
    subi r2, 1
    jnz .memmove_bwd
.memmove_done:
    ret
