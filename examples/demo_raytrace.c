/*
 * PATH-16 — Offline Grayscale Monte Carlo Path Tracer for Chip16
 * Written in C99 + Chip16 v2.0 math kernels and compiled with cc16 (-O2).
 *
 * Renders a 320x240 grayscale Cornell Box progressively (8x8 -> 4x4 -> 2x2
 * 1-SPP preview passes followed by full 1x1 scanline refinement) using pure
 * 16-bit integer + Chip16 v2.0 Q4.12 fixed-point arithmetic (zero FPU, zero
 * textures, fits comfortably inside Chip16's 64 KB RAM).
 *
 * Features:
 *   - Bounded N-bounce Monte Carlo path tracing (default: 5 bounces).
 *   - Multiple stratified samples per pixel (default: 8 SPP) for antialiasing,
 *     soft area-light penumbra shadows, indirect diffuse GI, and glossy blur.
 *   - Physically based materials (no textures):
 *       * Matte Lambertian diffuse (walls, floor, ceiling, pedestal, chalk sphere)
 *       * Polished mirror chrome sphere (metal, roughness 0.0)
 *       * Brushed / satin metal sphere (rough metal, roughness 0.28)
 *       * Dielectric glass sphere (IOR 1.5, Snell refraction, Schlick Fresnel,
 *         total internal reflection, and Fresnel-modulated caustic shadows)
 *   - Single rectangular ceiling area light with Next Event Estimation (NEE)
 *     and specular/diffuse separation to prevent double-counting.
 *   - Reinhard HDR tone mapping, approximate gamma 2.0 (sqrt), and selectable
 *     dithering (Bayer 4x4 ordered [default], Floyd-Steinberg, or flat 16-level).
 *
 * Controls (Pad 1 — polled between scanlines and after render completion):
 *   A      : Cycle Samples Per Pixel (8 -> 16 -> 1 -> 2 -> 4 -> 8) & re-render
 *   B      : Cycle Max Bounces       (5 -> 8 -> 1 -> 3 -> 5)       & re-render
 *   Select : Cycle Dithering Mode    (Bayer 4x4 -> Floyd-Steinberg -> None)
 *   Start  : Toggle Camera View      (Classic Front <-> Elevated 3/4) & re-render
 *
 * Tip: Use mash16's unlocked CPU speed option for fast rendering.
 */

#include <chip16.h>
#include <stdbool.h>
#include <stdint.h>

/* -------------------------------------------------------------------------
 * 16-Level Linear Grayscale Palette (Chip16 v2.0 canonical RGB byte order)
 *
 * Index 0 is pure black (#000000) displayed via BGC(0) whenever a foreground
 * pixel nibble is 0 (transparent). Indices 1..15 span #111111..#FFFFFF.
 * ------------------------------------------------------------------------- */
static const uint8_t gray_palette[48] = {
    0x00, 0x00, 0x00, /*  0 */
    0x11, 0x11, 0x11, /*  1 */
    0x22, 0x22, 0x22, /*  2 */
    0x33, 0x33, 0x33, /*  3 */
    0x44, 0x44, 0x44, /*  4 */
    0x55, 0x55, 0x55, /*  5 */
    0x66, 0x66, 0x66, /*  6 */
    0x77, 0x77, 0x77, /*  7 */
    0x88, 0x88, 0x88, /*  8 */
    0x99, 0x99, 0x99, /*  9 */
    0xAA, 0xAA, 0xAA, /* 10 */
    0xBB, 0xBB, 0xBB, /* 11 */
    0xCC, 0xCC, 0xCC, /* 12 */
    0xDD, 0xDD, 0xDD, /* 13 */
    0xEE, 0xEE, 0xEE, /* 14 */
    0xFF, 0xFF, 0xFF, /* 15 */
};

/* 4x4 Bayer ordered dithering threshold matrix (0..15) */
static const uint8_t bayer4[16] = {
     0u,  8u,  2u, 10u,
    12u,  4u, 14u,  6u,
     3u, 11u,  1u,  9u,
    15u,  7u, 13u,  5u,
};

/* -------------------------------------------------------------------------
 * Chip16 v2.0 Hardware-Accelerated Q4.12 Fixed-Point & 32-bit Math Kernels
 *
 * Uses Chip16 v2.0 single-cycle MULS, MULU, ADC, SBB, and DIVRU instructions
 * via naked section-isolated assembly kernels (garbage-collected container so
 * zero prologue/epilogue overhead is paid and the demo remains single-file).
 * ------------------------------------------------------------------------- */
#define FP_SHIFT   12
#define FP_ONE     4096
#define FP_TMIN    12    /* ~0.0029 minimum intersection distance */
#define FP_INF     30000 /* ~7.32 max distance (room diagonal is ~5.54) */

typedef struct {
    int16_t x;
    int16_t y;
    int16_t z;
} vec3_t;

/* ceil(sqrt((i + 1) * 2^24)) clamped to 65535 for i = 64..255 (index = (w >> 8) - 64).
 * Guarantees x0 >= sqrt(N) so 1 Newton step lands within {exact, exact + 1}. */
const uint16_t c16_sqrt16_lut[192] = {
    33024u, 33277u, 33528u, 33777u, 34024u, 34270u, 34514u, 34756u,
    34997u, 35236u, 35473u, 35709u, 35943u, 36175u, 36407u, 36636u,
    36864u, 37091u, 37317u, 37541u, 37764u, 37985u, 38205u, 38424u,
    38642u, 38859u, 39074u, 39288u, 39501u, 39713u, 39923u, 40133u,
    40341u, 40549u, 40755u, 40960u, 41165u, 41368u, 41570u, 41772u,
    41972u, 42171u, 42370u, 42567u, 42764u, 42960u, 43155u, 43348u,
    43542u, 43734u, 43925u, 44116u, 44306u, 44494u, 44683u, 44870u,
    45056u, 45242u, 45427u, 45612u, 45795u, 45978u, 46160u, 46341u,
    46522u, 46702u, 46881u, 47060u, 47238u, 47415u, 47592u, 47768u,
    47943u, 48118u, 48292u, 48465u, 48638u, 48810u, 48982u, 49152u,
    49323u, 49493u, 49662u, 49830u, 49999u, 50166u, 50333u, 50499u,
    50665u, 50831u, 50995u, 51160u, 51323u, 51486u, 51649u, 51811u,
    51973u, 52134u, 52295u, 52455u, 52615u, 52774u, 52932u, 53091u,
    53248u, 53406u, 53563u, 53719u, 53875u, 54030u, 54185u, 54340u,
    54494u, 54648u, 54801u, 54954u, 55107u, 55259u, 55410u, 55561u,
    55712u, 55862u, 56012u, 56162u, 56311u, 56460u, 56608u, 56756u,
    56904u, 57051u, 57198u, 57344u, 57491u, 57636u, 57782u, 57927u,
    58071u, 58216u, 58360u, 58503u, 58646u, 58789u, 58932u, 59074u,
    59216u, 59357u, 59498u, 59639u, 59780u, 59920u, 60060u, 60199u,
    60338u, 60477u, 60616u, 60754u, 60892u, 61030u, 61167u, 61304u,
    61440u, 61577u, 61713u, 61849u, 61984u, 62119u, 62254u, 62389u,
    62523u, 62657u, 62791u, 62924u, 63058u, 63191u, 63323u, 63455u,
    63588u, 63719u, 63851u, 63982u, 64113u, 64244u, 64374u, 64504u,
    64634u, 64764u, 64893u, 65022u, 65151u, 65280u, 65408u, 65535u,
};

/* 1536-entry rsqrt LUT for normalized top 11 bits in [512..2047] (3 KB in BSS):
 * c16_rsqrt_lut[idx - 512] = round(2^31 / sqrt((idx + 0.5) * 2^21)) in [32768..65535]. */
uint16_t c16_rsqrt_lut[1536];

extern int16_t  fp_mul(int16_t a, int16_t b);
extern int16_t  fp_mul_sat(int16_t a, int16_t b);
extern uint16_t ufp_mul(uint16_t a, uint16_t b);
extern uint16_t udiv32_16(uint16_t hi, uint16_t lo, uint16_t den);
extern int16_t  fp_div(int16_t num, int16_t den);
extern uint16_t isqrt32(uint16_t n_hi, uint16_t n_lo);
extern uint16_t rsqrt32_inv(uint16_t n_hi, uint16_t n_lo);
extern uint16_t mul_q10_inv(uint16_t d2_q10, uint16_t inv);
extern int16_t  vec3_dot(const vec3_t *a, const vec3_t *b);
extern uint16_t vec3_len2(const vec3_t *v, uint16_t *out_lo);
extern int16_t  sphere_disc_sqrt(const vec3_t *oc, int16_t b, uint16_t r2_hi, uint16_t r2_lo);
extern int16_t  sphere_disc_cached_sqrt(int16_t b, uint16_t c_hi, uint16_t c_lo);

/* Uncalled non-static wrapper; ld16 --gc-sections drops the wrapper and retains
 * each referenced naked kernel section with zero prologue/epilogue overhead. */
void _c16_math_v2_kernels(void) {
    __asm__(
        /* Signed Q4.12 multiply: round-half-away-from-zero((a * b) / 4096) */
        "section .text._fp_mul\n"
        "align 4\n"
        "_fp_mul:\n"
        "muls r0, r1, r2, r0\n"
        "ldi r3, 0x0800\n"
        "ldi r4, 0x07ff\n"
        "cmovn r3, r4\n"
        "add r0, r3\n"
        "adci r2, 0x0000\n"
        "shl r2, 4\n"
        "shr r0, 12\n"
        "or r0, r2\n"
        "ret\n"

        /* Unsigned Q4.12 multiply: (a * b + 2048) >> 12, saturating at 0xFFFF */
        "section .text._ufp_mul\n"
        "align 4\n"
        "_ufp_mul:\n"
        "mulu r0, r1, r2, r0\n"
        "addi r0, 0x0800\n"
        "adci r2, 0x0000\n"
        "cmpi r2, 0x1000\n"
        "jae .Lk_ufp_sat\n"
        "shl r2, 4\n"
        "shr r0, 12\n"
        "or r0, r2\n"
        "ret\n"
        ".Lk_ufp_sat:\n"
        "ldi r0, 0xffff\n"
        "ret\n"

        /* Exact dot product returning rounded Q4.12 (19 cycles, bit-exact) */
        "section .text._vec3_dot\n"
        "align 4\n"
        "_vec3_dot:\n"
        "ldm r2, r0, 0x0000\n"
        "ldm r3, r1, 0x0000\n"
        "muls r2, r3, r4, r5\n"
        "ldm r2, r0, 0x0002\n"
        "ldm r3, r1, 0x0002\n"
        "muls r2, r3, r6, r7\n"
        "add r5, r7\n"
        "adc r4, r6, r4\n"
        "ldm r2, r0, 0x0004\n"
        "ldm r3, r1, 0x0004\n"
        "muls r2, r3, r6, r7\n"
        "add r5, r7\n"
        "adc r4, r6, r4\n"
        "addi r5, 0x0800\n"
        "adci r4, 0x0000\n"
        "shl r4, 4\n"
        "shr r5, 12\n"
        "or r4, r5, r0\n"
        "ret\n"

        /* Exact 32-bit squared length: returns hi in r0, stores lo to *out_lo */
        "section .text._vec3_len2\n"
        "align 4\n"
        "_vec3_len2:\n"
        "ldm r2, r0, 0x0000\n"
        "muls r2, r2, r4, r5\n"
        "ldm r2, r0, 0x0002\n"
        "muls r2, r2, r6, r7\n"
        "add r5, r7\n"
        "adc r4, r6, r4\n"
        "ldm r2, r0, 0x0004\n"
        "muls r2, r2, r6, r7\n"
        "add r5, r7\n"
        "adc r4, r6, r4\n"
        "stm r5, r1, 0x0000\n"
        "mov r0, r4\n"
        "ret\n"

        /* Exact unsigned 32 / 16 -> 16 division using hardware DIVRU (saturates 0xFFFF) */
        "section .text._udiv32_16\n"
        "align 4\n"
        "_udiv32_16:\n"
        "cmpi r2, 0x0000\n"
        "jz .Lk_udiv_sat\n"
        "cmp r0, r2\n"
        "jae .Lk_udiv_sat\n"
        "cmpi r2, 0x0100\n"
        "jbe .Lk_udiv_256\n"
        "cmpi r2, 0x1000\n"
        "jbe .Lk_udiv_4096\n"
        "cmpi r2, 0x2000\n"
        "jbe .Lk_udiv_8192\n"
        "cmpi r2, 0x4000\n"
        "jbe .Lk_udiv_16384\n"
        "ldi r5, 0x0010\n"
        ".Lk_udiv_bit:\n"
        "add r1, r1\n"
        "adc r0, r0, r0\n"
        "jc .Lk_udiv_sub\n"
        "cmp r0, r2\n"
        "jb .Lk_udiv_nxt\n"
        ".Lk_udiv_sub:\n"
        "sub r0, r2\n"
        "ori r1, 0x0001\n"
        ".Lk_udiv_nxt:\n"
        "subi r5, 0x0001\n"
        "jnz .Lk_udiv_bit\n"
        "mov r0, r1\n"
        "ret\n"
        ".Lk_udiv_sat:\n"
        "ldi r0, 0xffff\n"
        "ret\n"
        ".Lk_udiv_256:\n"
        "shl r0, 8\n"
        "mov r3, r1\n"
        "shr r3, 8\n"
        "or r0, r3\n"
        "divru r0, r2, r4, r0\n"
        "shl r0, 8\n"
        "andi r1, 0x00ff\n"
        "or r0, r1\n"
        "divru r0, r2, r0, r3\n"
        "shl r4, 8\n"
        "or r0, r4\n"
        "ret\n"
        ".Lk_udiv_4096:\n"
        "shl r0, 4\n"
        "mov r3, r1\n"
        "shr r3, 12\n"
        "or r0, r3\n"
        "divru r0, r2, r4, r0\n"
        "shl r0, 4\n"
        "mov r3, r1\n"
        "shr r3, 8\n"
        "andi r3, 0x000f\n"
        "or r0, r3\n"
        "divru r0, r2, r5, r0\n"
        "shl r4, 4\n"
        "or r4, r5\n"
        "shl r0, 4\n"
        "mov r3, r1\n"
        "shr r3, 4\n"
        "andi r3, 0x000f\n"
        "or r0, r3\n"
        "divru r0, r2, r5, r0\n"
        "shl r4, 4\n"
        "or r4, r5\n"
        "shl r0, 4\n"
        "andi r1, 0x000f\n"
        "or r0, r1\n"
        "divru r0, r2, r5, r0\n"
        "shl r4, 4\n"
        "or r4, r5, r0\n"
        "ret\n"
        ".Lk_udiv_8192:\n"
        "ldi r4, 0x0000\n"
        "ldi r5, 0x0005\n"
        ".Lk_udiv_8k_lp:\n"
        "mov r3, r1\n"
        "shr r3, 13\n"
        "shl r1, 3\n"
        "shl r0, 3\n"
        "or r0, r3\n"
        "divru r0, r2, r6, r0\n"
        "shl r4, 3\n"
        "or r4, r6\n"
        "subi r5, 0x0001\n"
        "jnz .Lk_udiv_8k_lp\n"
        "shr r1, 15\n"
        "shl r0, 1\n"
        "or r0, r1\n"
        "divru r0, r2, r6, r0\n"
        "shl r4, 1\n"
        "or r4, r6, r0\n"
        "ret\n"
        ".Lk_udiv_16384:\n"
        "ldi r4, 0x0000\n"
        "ldi r5, 0x0008\n"
        ".Lk_udiv_16k_lp:\n"
        "mov r3, r1\n"
        "shr r3, 14\n"
        "shl r1, 2\n"
        "shl r0, 2\n"
        "or r0, r3\n"
        "divru r0, r2, r6, r0\n"
        "shl r4, 2\n"
        "or r4, r6\n"
        "subi r5, 0x0001\n"
        "jnz .Lk_udiv_16k_lp\n"
        "mov r0, r4\n"
        "ret\n"

        /* Signed Q4.12 divide: (num << 12) / den clamped to [-32767, +32767] */
        "section .text._fp_div\n"
        "align 4\n"
        "_fp_div:\n"
        "cmpi r1, 0x0000\n"
        "jnz .Lk_fdiv_nz\n"
        "cmpi r0, 0x0000\n"
        "ldi r0, 0x7fff\n"
        "jge .Lk_fdiv_ret\n"
        "ldi r0, 0x8001\n"
        ".Lk_fdiv_ret:\n"
        "ret\n"
        ".Lk_fdiv_nz:\n"
        "xor r0, r1, r7\n"
        "cmpi r0, 0x0000\n"
        "jge .Lk_fdiv_p0\n"
        "neg r0\n"
        ".Lk_fdiv_p0:\n"
        "cmpi r0, 0x7fff\n"
        "jbe .Lk_fdiv_c0\n"
        "ldi r0, 0x7fff\n"
        ".Lk_fdiv_c0:\n"
        "cmpi r1, 0x0000\n"
        "jge .Lk_fdiv_p1\n"
        "neg r1\n"
        ".Lk_fdiv_p1:\n"
        "cmpi r1, 0x1000\n"
        "ja .Lk_fdiv_slow\n"
        "divru r0, r1, r4, r0\n"
        "cmpi r4, 0x0008\n"
        "jae .Lk_fdiv_clamp\n"
        "shl r0, 4\n"
        "divru r0, r1, r5, r0\n"
        "shl r4, 4\n"
        "or r4, r5\n"
        "shl r0, 4\n"
        "divru r0, r1, r5, r0\n"
        "shl r4, 4\n"
        "or r4, r5\n"
        "shl r0, 4\n"
        "divru r0, r1, r5, r0\n"
        "shl r4, 4\n"
        "or r4, r5, r0\n"
        "jmp .Lk_fdiv_sign\n"
        ".Lk_fdiv_clamp:\n"
        "ldi r0, 0x7fff\n"
        "jmp .Lk_fdiv_sign\n"
        ".Lk_fdiv_slow:\n"
        "push r7\n"
        "mov r2, r1\n"
        "mov r1, r0\n"
        "shr r0, 4\n"
        "shl r1, 12\n"
        "call _udiv32_16\n"
        "pop r7\n"
        "cmpi r0, 0x7fff\n"
        "jbe .Lk_fdiv_sign\n"
        "ldi r0, 0x7fff\n"
        ".Lk_fdiv_sign:\n"
        "cmpi r7, 0x0000\n"
        "jge .Lk_fdiv_done\n"
        "neg r0\n"
        ".Lk_fdiv_done:\n"
        "ret\n"

        /* Exact 32-bit integer sqrt: ceil-LUT seed + 1 Newton step + 1 MULU check */
        "section .text._isqrt32\n"
        "align 4\n"
        "_isqrt32:\n"
        "cmpi r0, 0x0000\n"
        "jnz .Lk_sq32\n"
        "cmpi r1, 0x0000\n"
        "jz .Lk_sq_zero\n"
        "mov r2, r1\n"
        "ldi r3, 0x0008\n"
        "cmpi r2, 0x0100\n"
        "jae .Lk_sq16_a\n"
        "shl r2, 8\n"
        "addi r3, 0x0004\n"
        ".Lk_sq16_a:\n"
        "cmpi r2, 0x1000\n"
        "jae .Lk_sq16_b\n"
        "shl r2, 4\n"
        "addi r3, 0x0002\n"
        ".Lk_sq16_b:\n"
        "cmpi r2, 0x4000\n"
        "jae .Lk_sq16_c\n"
        "shl r2, 2\n"
        "addi r3, 0x0001\n"
        ".Lk_sq16_c:\n"
        "shr r2, 8\n"
        "subi r2, 0x0040\n"
        "shl r2, 1\n"
        "ldi r4, _c16_sqrt16_lut\n"
        "add r2, r4\n"
        "ldm r2, r2\n"
        "shr r2, r3\n"
        "divu r1, r2, r0\n"
        "add r0, r2\n"
        "shr r0, 1\n"
        "mulu r0, r0, r5, r4\n"
        "cmpi r5, 0x0000\n"
        "jnz .Lk_sq16_dec\n"
        "cmp r4, r1\n"
        "jbe .Lk_sq_zero\n"
        ".Lk_sq16_dec:\n"
        "subi r0, 0x0001\n"
        ".Lk_sq_zero:\n"
        "ret\n"
        ".Lk_sq32:\n"
        "push r8\n"
        "push r9\n"
        "push ra\n"
        "mov r8, r0\n"
        "mov r9, r1\n"
        "mov r2, r0\n"
        "mov r4, r1\n"
        "ldi r3, 0x0000\n"
        "cmpi r2, 0x0100\n"
        "jae .Lk_sq32_a\n"
        "shl r2, 8\n"
        "mov r5, r4\n"
        "shr r5, 8\n"
        "or r2, r5\n"
        "shl r4, 8\n"
        "addi r3, 0x0004\n"
        ".Lk_sq32_a:\n"
        "cmpi r2, 0x1000\n"
        "jae .Lk_sq32_b\n"
        "shl r2, 4\n"
        "mov r5, r4\n"
        "shr r5, 12\n"
        "or r2, r5\n"
        "shl r4, 4\n"
        "addi r3, 0x0002\n"
        ".Lk_sq32_b:\n"
        "cmpi r2, 0x4000\n"
        "jae .Lk_sq32_c\n"
        "shl r2, 2\n"
        "mov r5, r4\n"
        "shr r5, 14\n"
        "or r2, r5\n"
        "addi r3, 0x0001\n"
        ".Lk_sq32_c:\n"
        "shr r2, 8\n"
        "subi r2, 0x0040\n"
        "shl r2, 1\n"
        "ldi r4, _c16_sqrt16_lut\n"
        "add r2, r4\n"
        "ldm r2, r2\n"
        "shr r2, r3\n"
        "mov ra, r2\n"
        "mov r0, r8\n"
        "mov r1, r9\n"
        "call _udiv32_16\n"
        "add r0, ra\n"
        "setc r2\n"
        "shl r2, 15\n"
        "shr r0, 1\n"
        "or r0, r2\n"
        "mulu r0, r0, r2, r3\n"
        "cmp r2, r8\n"
        "ja .Lk_sq32_dec\n"
        "jb .Lk_sq32_ok\n"
        "cmp r3, r9\n"
        "jbe .Lk_sq32_ok\n"
        ".Lk_sq32_dec:\n"
        "subi r0, 0x0001\n"
        ".Lk_sq32_ok:\n"
        "pop ra\n"
        "pop r9\n"
        "pop r8\n"
        "ret\n"

        /* Sphere discriminant: disc = b^2 + r2 - oc^2; returns isqrt32(disc) or -1 */
        "section .text._sphere_disc_sqrt\n"
        "align 4\n"
        "_sphere_disc_sqrt:\n"
        "muls r1, r1, r4, r5\n"
        "add r5, r3\n"
        "adc r4, r2, r4\n"
        "ldm r1, r0, 0x0000\n"
        "muls r1, r1, r6, r7\n"
        "sub r5, r7\n"
        "sbb r4, r6, r4\n"
        "ldm r1, r0, 0x0002\n"
        "muls r1, r1, r6, r7\n"
        "sub r5, r7\n"
        "sbb r4, r6, r4\n"
        "ldm r1, r0, 0x0004\n"
        "muls r1, r1, r6, r7\n"
        "sub r5, r7\n"
        "sbb r4, r6, r4\n"
        "cmpi r4, 0x0000\n"
        "jl .Lk_disc_neg\n"
        "mov r0, r4\n"
        "mov r1, r5\n"
        "jmp _isqrt32\n"
        ".Lk_disc_neg:\n"
        "ldi r0, 0xffff\n"
        "ret\n"

        /* Cached-origin sphere discriminant: disc = b^2 - (oc^2 - r^2) */
        "section .text._sphere_disc_cached_sqrt\n"
        "align 4\n"
        "_sphere_disc_cached_sqrt:\n"
        "muls r0, r0, r4, r5\n"
        "sub r5, r2\n"
        "sbb r4, r1, r4\n"
        "cmpi r4, 0x0000\n"
        "jl .Lk_cdisc_neg\n"
        "mov r0, r4\n"
        "mov r1, r5\n"
        "jmp _isqrt32\n"
        ".Lk_cdisc_neg:\n"
        "ldi r0, 0xffff\n"
        "ret\n"

        /* Signed Q4.12 multiply with saturation to [-32767, +32767] */
        "section .text._fp_mul_sat\n"
        "align 4\n"
        "_fp_mul_sat:\n"
        "muls r0, r1, r2, r0\n"
        "ldi r3, 0x0800\n"
        "ldi r4, 0x07ff\n"
        "cmovn r3, r4\n"
        "add r0, r3\n"
        "adci r2, 0x0000\n"
        "cmpi r2, 0x07ff\n"
        "jg .Lk_fms_pos\n"
        "cmpi r2, 0xf800\n"
        "jl .Lk_fms_neg\n"
        "shl r2, 4\n"
        "shr r0, 12\n"
        "or r0, r2\n"
        "cmpi r0, 0x8000\n"
        "jz .Lk_fms_neg\n"
        "ret\n"
        ".Lk_fms_pos:\n"
        "ldi r0, 0x7fff\n"
        "ret\n"
        ".Lk_fms_neg:\n"
        "ldi r0, 0x8001\n"
        "ret\n"

        /* Fast direct inv = (1 << 24) / sqrt(n_hi:n_lo) via 1536-entry LUT (requires n_hi >= 1) */
        "section .text._rsqrt32_inv\n"
        "align 4\n"
        "_rsqrt32_inv:\n"
        "ldi r3, 0x0007\n"
        "cmpi r0, 0x0100\n"
        "jae .Lk_rsq_a\n"
        "shl r0, 8\n"
        "mov r4, r1\n"
        "shr r4, 8\n"
        "or r0, r4\n"
        "shl r1, 8\n"
        "subi r3, 0x0004\n"
        ".Lk_rsq_a:\n"
        "cmpi r0, 0x1000\n"
        "jae .Lk_rsq_b\n"
        "shl r0, 4\n"
        "mov r4, r1\n"
        "shr r4, 12\n"
        "or r0, r4\n"
        "shl r1, 4\n"
        "subi r3, 0x0002\n"
        ".Lk_rsq_b:\n"
        "cmpi r0, 0x4000\n"
        "jae .Lk_rsq_c\n"
        "shl r0, 2\n"
        "shr r1, 14\n"
        "or r0, r1\n"
        "subi r3, 0x0001\n"
        ".Lk_rsq_c:\n"
        "shr r0, 5\n"
        "subi r0, 0x0200\n"
        "shl r0, 1\n"
        "ldi r4, _c16_rsqrt_lut\n"
        "add r0, r4\n"
        "ldm r0, r0\n"
        "shr r0, r3\n"
        "ret\n"

        /* Recover dist (Q4.12) = round((d2_q10 * inv) / 1024) */
        "section .text._mul_q10_inv\n"
        "align 4\n"
        "_mul_q10_inv:\n"
        "mulu r0, r1, r2, r0\n"
        "addi r0, 0x0200\n"
        "adci r2, 0x0000\n"
        "shl r2, 6\n"
        "shr r0, 10\n"
        "or r0, r2\n"
        "ret\n"

        "section .text.__c16_math_v2_kernels\n"
    );
}

/* Accumulate 32-bit: (ahi, alo) += (bhi, blo) */
#define ADD32(ahi, alo, bhi, blo) do {                                        \
    uint16_t _nlo = (uint16_t)((alo) + (blo));                                \
    (ahi) = (uint16_t)((ahi) + (bhi) + (_nlo < (alo) ? 1u : 0u));             \
    (alo) = _nlo;                                                             \
} while (0)

/* Subtract 32-bit: (ahi, alo) -= (bhi, blo) */
#define SUB32(ahi, alo, bhi, blo) do {                                        \
    uint16_t _bor = ((alo) < (blo)) ? 1u : 0u;                                \
    (alo) = (uint16_t)((alo) - (blo));                                        \
    (ahi) = (uint16_t)((ahi) - (bhi) - _bor);                                 \
} while (0)

/* Normalize vector in place to Q4.12 unit length (4096) via direct rsqrt LUT */
static void vec3_normalize(vec3_t *v) {
    uint16_t hi, lo;

    hi = vec3_len2(v, &lo);
    if (hi == 0u) {
        if (lo == 0u) {
            v->x = 0;
            v->y = FP_ONE;
            v->z = 0;
            return;
        }
        /* Short vector (len < 256): scale up by 8x so hi >= 1 (or use exact fallback) */
        v->x = (int16_t)(v->x << 3);
        v->y = (int16_t)(v->y << 3);
        v->z = (int16_t)(v->z << 3);
        hi = vec3_len2(v, &lo);
        if (hi == 0u) {
            uint16_t len = isqrt32(0u, lo);
            if (len == 0u) {
                v->x = 0;
                v->y = FP_ONE;
                v->z = 0;
                return;
            }
            v->x = fp_div(v->x, (int16_t)len);
            v->y = fp_div(v->y, (int16_t)len);
            v->z = fp_div(v->z, (int16_t)len);
            return;
        }
    }

    uint16_t inv = rsqrt32_inv(hi, lo);
    int16_t vx = v->x;
    int16_t vy = v->y;
    int16_t vz = v->z;
    uint16_t ax = (vx < 0) ? (uint16_t)(0u - (uint16_t)vx) : (uint16_t)vx;
    uint16_t ay = (vy < 0) ? (uint16_t)(0u - (uint16_t)vy) : (uint16_t)vy;
    uint16_t az = (vz < 0) ? (uint16_t)(0u - (uint16_t)vz) : (uint16_t)vz;
    int16_t nx = (int16_t)ufp_mul(ax, inv);
    int16_t ny = (int16_t)ufp_mul(ay, inv);
    int16_t nz = (int16_t)ufp_mul(az, inv);
    v->x = (vx < 0) ? (int16_t)(-nx) : nx;
    v->y = (vy < 0) ? (int16_t)(-ny) : ny;
    v->z = (vz < 0) ? (int16_t)(-nz) : nz;
}

/* -------------------------------------------------------------------------
 * Hardware PRNG (Chip16 v2.0 single-cycle RND) & Cosine-Hemisphere LUT
 * ------------------------------------------------------------------------- */
static inline uint16_t rng_u16(void) {
    return c16_rnd(0xFFFFu);
}

static inline uint16_t rand_q12(void) {
    return (uint16_t)(c16_rnd(0xFFFFu) >> 4);
}

static inline int16_t rand_signed_q12(void) {
    return (int16_t)((int16_t)(c16_rnd(0xFFFFu) >> 3) - 4096);
}

/* Uniform random point inside unit sphere (Q4.12) */
static void rand_in_unit_sphere(vec3_t *out) {
    uint16_t tries;
    for (tries = 0u; tries < 16u; tries++) {
        vec3_t p;
        p.x = rand_signed_q12();
        p.y = rand_signed_q12();
        p.z = rand_signed_q12();
        uint16_t lo;
        uint16_t hi = vec3_len2(&p, &lo);
        /* Accept if 0.0156 < |v|^2 <= 1.0 (hi < 256 and not near 0) */
        if (hi < 256u && (hi > 3u || lo > 0u)) {
            *out = p;
            return;
        }
    }
    out->x = 0;
    out->y = 2048;
    out->z = 0;
}

/* 1024-entry cosine-weighted unit hemisphere table around +Y (6 KB in BSS).
 * Combined with 8-way dihedral symmetry (sign flips + x/z swap) on lookup,
 * yields 8,192 distinct unit directions with zero sqrt/div per diffuse bounce. */
#define COS_LUT_SIZE 1024u
#define COS_LUT_MASK 1023u
static vec3_t cos_hemi_lut[COS_LUT_SIZE];

static void init_math_luts(void) {
    uint16_t i;
    /* 1. Build 1536-entry rsqrt LUT */
    for (i = 0u; i < 1536u; i++) {
        uint16_t idx = (uint16_t)(i + 512u);
        uint16_t hi = (uint16_t)((idx << 5) + 16u);
        uint16_t s = isqrt32(hi, 0u);
        c16_rsqrt_lut[i] = udiv32_16(0x8000u, 0x0000u, s);
    }

    /* 2. Build 1024-entry cosine-weighted unit hemisphere LUT around +Y */
    for (i = 0u; i < COS_LUT_SIZE; i++) {
        vec3_t u, d;
        rand_in_unit_sphere(&u);
        vec3_normalize(&u);
        d.x = u.x;
        d.y = (int16_t)(FP_ONE + u.y);
        d.z = u.z;
        int16_t ax = (d.x < 0) ? (int16_t)(-d.x) : d.x;
        int16_t ay = (d.y < 0) ? (int16_t)(-d.y) : d.y;
        int16_t az = (d.z < 0) ? (int16_t)(-d.z) : d.z;
        if ((uint16_t)(ax + ay + az) < 256u) {
            d.x = 0;
            d.y = FP_ONE;
            d.z = 0;
        } else {
            vec3_normalize(&d);
        }
        cos_hemi_lut[i] = d;
    }
}

/* Cosine-weighted hemisphere bounce around normal n (zero sqrt/div!).
 * Uses 1-cycle axis swizzle for 97.8% axis-aligned hits and Duff's branchless
 * orthonormal basis for the remaining 2.2% curved diffuse hits. */
static void sample_cosine_hemisphere(const vec3_t *n, int8_t axis_norm, vec3_t *out) {
    uint16_t r = c16_rnd(0xFFFFu);
    const vec3_t *e = &cos_hemi_lut[r & COS_LUT_MASK];
    int16_t ux = e->x;
    int16_t uy = e->y;
    int16_t uz = e->z;
    if (r & 0x0400u) ux = (int16_t)(-ux);
    if (r & 0x0800u) uz = (int16_t)(-uz);
    if (r & 0x1000u) { int16_t tmp = ux; ux = uz; uz = tmp; }

    if (axis_norm != 0) {
        switch (axis_norm) {
            case  1: out->x =  uy; out->y =  ux; out->z =  uz; return;
            case -1: out->x = (int16_t)(-uy); out->y =  ux; out->z = (int16_t)(-uz); return;
            case  2: out->x =  ux; out->y =  uy; out->z =  uz; return;
            case -2: out->x =  ux; out->y = (int16_t)(-uy); out->z = (int16_t)(-uz); return;
            case  3: out->x =  ux; out->y =  uz; out->z =  uy; return;
            default: out->x =  ux; out->y = (int16_t)(-uz); out->z = (int16_t)(-uy); return;
        }
    }

    /* General normal (matte chalk sphere): Duff 2017 branchless ONB */
    int16_t nx = n->x, ny = n->y, nz = n->z;
    int16_t sgn = (nz >= 0) ? 1 : -1;
    int16_t a = fp_div(-FP_ONE, (int16_t)((sgn > 0 ? FP_ONE : -FP_ONE) + nz));
    int16_t b = fp_mul(fp_mul(nx, ny), a);
    int16_t nxa = fp_mul(fp_mul(nx, nx), a);
    int16_t nya = fp_mul(fp_mul(ny, ny), a);

    int16_t tx = (int16_t)(FP_ONE + (sgn > 0 ? nxa : (int16_t)(-nxa)));
    int16_t ty = (sgn > 0) ? b : (int16_t)(-b);
    int16_t tz = (sgn > 0) ? (int16_t)(-nx) : nx;

    int16_t bx = b;
    int16_t by = (int16_t)((sgn > 0 ? FP_ONE : -FP_ONE) + nya);
    int16_t bz = (int16_t)(-ny);

    out->x = (int16_t)(fp_mul(ux, tx) + fp_mul(uy, nx) + fp_mul(uz, bx));
    out->y = (int16_t)(fp_mul(ux, ty) + fp_mul(uy, ny) + fp_mul(uz, by));
    out->z = (int16_t)(fp_mul(ux, tz) + fp_mul(uy, nz) + fp_mul(uz, bz));
}

/* -------------------------------------------------------------------------
 * Scene & Material Definitions (Cornell Box + 1 Area Light + 4 Spheres + Box)
 * ------------------------------------------------------------------------- */
#define MAT_DIFFUSE  0u
#define MAT_METAL    1u
#define MAT_GLASS    2u
#define MAT_LIGHT    3u

/* Room interior bounds in Q4.12 */
#define ROOM_MIN_X  (-5530)  /* -1.35 */
#define ROOM_MAX_X  ( 5530)  /* +1.35 */
#define ROOM_MIN_Y  (-4096)  /* -1.00 (floor) */
#define ROOM_MAX_Y  ( 4096)  /* +1.00 (ceiling) */
#define ROOM_MIN_Z  (-4915)  /* -1.20 (back wall) */
#define ROOM_MAX_Z  (13107)  /* +3.20 (front wall behind camera) */

/* Wall albedos (Q4.12 in [0..4096]) — asymmetric left/right for rich grayscale GI */
#define ALB_LEFT_WALL   655u  /* 0.16 dark charcoal */
#define ALB_RIGHT_WALL 3564u  /* 0.87 bright plaster */
#define ALB_FLOOR      2294u  /* 0.56 neutral stone */
#define ALB_CEILING    2949u  /* 0.72 light plaster */
#define ALB_BACK_WALL  2785u  /* 0.68 mid-light wall */
#define ALB_FRONT_WALL  737u  /* 0.18 dim back-of-camera wall */

/* Single rectangular ceiling area light (flush below ceiling) */
#define LIGHT_Y        4080   /* +0.996 */
#define LIGHT_HALF_X   1720   /* +/- 0.42 (width 0.84) */
#define LIGHT_HALF_Z   1720   /* +/- 0.42 (depth 0.84) */
#define LIGHT_EMIT     57344u /* 14.0 in unsigned Q4.12 */
#define INDIRECT_EMIT  2048u  /* 0.5 firefly clamp for indirect diffuse->specular->light */
/* LIGHT_POWER = Le * Area / pi = 14.0 * (0.84 * 0.84) / 3.14159 = 3.144 -> 12880 */
#define LIGHT_POWER    12880u

/* Glass optical constants (IOR = 1.52 crown glass) */
#define GLASS_ETA_IN    2695  /* 1.0 / 1.52 = 0.6579 */
#define GLASS_ETA2_IN   1773  /* (1/1.52)^2 = 0.4328 */
#define GLASS_ETA_OUT   6226  /* 1.52 */
#define GLASS_ETA2_OUT  9463  /* 1.52^2 = 2.3104 */
#define GLASS_R0         175  /* ((1 - 1.52)/(1 + 1.52))^2 = 0.0426 */

typedef struct {
    int16_t cx, cy, cz;
    int16_t radius;
    int16_t inv_radius;  /* 4096 / radius in Q4.12 */
    uint16_t r2_hi;      /* radius^2 in Q8.24 (hi, lo) */
    uint16_t r2_lo;
    uint8_t mat_type;
    uint16_t albedo;     /* Q4.12 reflectance/tint */
    int16_t roughness;   /* Q4.12 fuzz for metal */
} sphere_t;

typedef struct {
    int16_t min_x, min_y, min_z;
    int16_t max_x, max_y, max_z;
    uint16_t albedo;
} aabb_t;

#define NUM_SPHERES 4u

static sphere_t spheres[NUM_SPHERES];

/* Back-right dark slate matte pedestal box (high-contrast edge behind glass!) */
static const aabb_t pedestal = {
    1884, -4096, -3891, /* min: (+0.46, -1.00, -0.95) */
    4424,  -737, -1720, /* max: (+1.08, -0.18, -0.42) */
     614u               /* albedo: 0.15 dark matte slate */
};

static void init_scene(void) {
    /* Sphere 0: Large Polished Mirror Chrome Sphere (back-left, resting on floor) */
    spheres[0].cx = -2376;      /* -0.58 */
    spheres[0].cy = -2130;      /* -0.52 (bottom at -1.00) */
    spheres[0].cz = -1556;      /* -0.38 */
    spheres[0].radius = 1966;   /*  0.48 */
    spheres[0].mat_type = MAT_METAL;
    spheres[0].albedo = 3768u;  /*  0.92 high-reflectance chrome */
    spheres[0].roughness = 0;   /*  perfect mirror */

    /* Sphere 1: Solid Dielectric Glass Sphere (front-right, refracts dark pedestal & bright walls!) */
    spheres[1].cx =  1393;      /* +0.34 */
    spheres[1].cy = -2376;      /* -0.58 (bottom at -1.00) */
    spheres[1].cz =  1884;      /* +0.46 */
    spheres[1].radius = 1720;   /*  0.42 */
    spheres[1].mat_type = MAT_GLASS;
    spheres[1].albedo = 3973u;  /*  0.97 clear crystal tint */
    spheres[1].roughness = 0;

    /* Sphere 2: Brushed / Satin Metal Sphere (resting on top of dark pedestal y = -0.18) */
    spheres[2].cx =  3154;      /* +0.77 */
    spheres[2].cy =   573;      /* +0.14 (bottom at -0.18) */
    spheres[2].cz = -2785;      /* -0.68 */
    spheres[2].radius = 1311;   /*  0.32 */
    spheres[2].mat_type = MAT_METAL;
    spheres[2].albedo = 3482u;  /*  0.85 satin aluminum */
    spheres[2].roughness = 1147;/*  0.28 brushed glossy sheen */

    /* Sphere 3: Matte Chalk Sphere (front-left, resting on floor) */
    spheres[3].cx = -2662;      /* -0.65 */
    spheres[3].cy = -3113;      /* -0.76 (bottom at -1.00) */
    spheres[3].cz =  1720;      /* +0.42 */
    spheres[3].radius = 983;    /*  0.24 */
    spheres[3].mat_type = MAT_DIFFUSE;
    spheres[3].albedo = 3604u;  /*  0.88 matte chalk white */
    spheres[3].roughness = 0;

    uint16_t i;
    for (i = 0u; i < NUM_SPHERES; i++) {
        vec3_t rv;
        uint16_t lo;
        spheres[i].inv_radius = fp_div(FP_ONE, spheres[i].radius);
        rv.x = spheres[i].radius;
        rv.y = 0;
        rv.z = 0;
        spheres[i].r2_hi = vec3_len2(&rv, &lo);
        spheres[i].r2_lo = lo;
    }

    init_math_luts();
}

/* -------------------------------------------------------------------------
 * Ray-Scene Intersection & Shadow Transmittance
 * ------------------------------------------------------------------------- */
typedef struct {
    int16_t t;
    vec3_t pos;
    vec3_t normal;
    uint8_t mat_type;
    int8_t axis_norm; /* 0 = general, +/-1 = +/-X, +/-2 = +/-Y, +/-3 = +/-Z */
    uint16_t albedo;
    int16_t roughness;
} hit_t;

typedef struct {
    vec3_t oc[NUM_SPHERES];
    uint16_t c_hi[NUM_SPHERES]; /* oc^2 - r^2 */
    uint16_t c_lo[NUM_SPHERES];
} prim_sphere_cache_t;

static prim_sphere_cache_t prim_cache;

static void init_prim_sphere_cache(const vec3_t *cam_ro) {
    uint16_t i;
    for (i = 0u; i < NUM_SPHERES; i++) {
        const sphere_t *sp = &spheres[i];
        vec3_t oc;
        uint16_t hi, lo;
        oc.x = (int16_t)(cam_ro->x - sp->cx);
        oc.y = (int16_t)(cam_ro->y - sp->cy);
        oc.z = (int16_t)(cam_ro->z - sp->cz);
        prim_cache.oc[i] = oc;
        hi = vec3_len2(&oc, &lo);
        SUB32(hi, lo, sp->r2_hi, sp->r2_lo);
        prim_cache.c_hi[i] = hi;
        prim_cache.c_lo[i] = lo;
    }
}

static inline int16_t axis_dot(const vec3_t *v, int8_t axis_norm) {
    switch (axis_norm) {
        case  1: return v->x;
        case -1: return (int16_t)(-v->x);
        case  2: return v->y;
        case -2: return (int16_t)(-v->y);
        case  3: return v->z;
        default: return (int16_t)(-v->z);
    }
}

static bool intersect_aabb(const vec3_t *ro, const vec3_t *rd,
                           const vec3_t *inv_rd,
                           int16_t max_t, int16_t *out_t, vec3_t *out_n,
                           int8_t *out_axis_norm) {
    int16_t rox = ro->x, roy = ro->y, roz = ro->z;
    int16_t rdx = rd->x, rdy = rd->y, rdz = rd->z;

    /* Fast directional rejection before any division */
    if ((rox < pedestal.min_x && rdx <= 0) || (rox > pedestal.max_x && rdx >= 0)) return false;
    if ((roy < pedestal.min_y && rdy <= 0) || (roy > pedestal.max_y && rdy >= 0)) return false;
    if ((roz < pedestal.min_z && rdz <= 0) || (roz > pedestal.max_z && rdz >= 0)) return false;

    int16_t t_near = FP_TMIN;
    int16_t t_far = max_t;
    int8_t hit_axis = -1;
    int8_t hit_sign = 0;
    int16_t t0, t1, tmp;

    /* X slab */
    if (rdx > -8 && rdx < 8) {
        if (rox < pedestal.min_x || rox > pedestal.max_x) return false;
    } else {
        int8_t sgn = -1;
        int16_t inv = inv_rd ? inv_rd->x : ((rdx > 512 || rdx < -512) ? fp_div(FP_ONE, rdx) : 0);
        if (inv != 0) {
            t0 = fp_mul_sat((int16_t)(pedestal.min_x - rox), inv);
            t1 = fp_mul_sat((int16_t)(pedestal.max_x - rox), inv);
        } else {
            t0 = fp_div((int16_t)(pedestal.min_x - rox), rdx);
            t1 = fp_div((int16_t)(pedestal.max_x - rox), rdx);
        }
        if (t0 > t1) { tmp = t0; t0 = t1; t1 = tmp; sgn = 1; }
        if (t0 > t_near) { t_near = t0; hit_axis = 0; hit_sign = sgn; }
        if (t1 < t_far)  { t_far = t1; }
        if (t_near > t_far) return false;
    }

    /* Y slab */
    if (rdy > -8 && rdy < 8) {
        if (roy < pedestal.min_y || roy > pedestal.max_y) return false;
    } else {
        int8_t sgn = -1;
        int16_t inv = inv_rd ? inv_rd->y : ((rdy > 512 || rdy < -512) ? fp_div(FP_ONE, rdy) : 0);
        if (inv != 0) {
            t0 = fp_mul_sat((int16_t)(pedestal.min_y - roy), inv);
            t1 = fp_mul_sat((int16_t)(pedestal.max_y - roy), inv);
        } else {
            t0 = fp_div((int16_t)(pedestal.min_y - roy), rdy);
            t1 = fp_div((int16_t)(pedestal.max_y - roy), rdy);
        }
        if (t0 > t1) { tmp = t0; t0 = t1; t1 = tmp; sgn = 1; }
        if (t0 > t_near) { t_near = t0; hit_axis = 1; hit_sign = sgn; }
        if (t1 < t_far)  { t_far = t1; }
        if (t_near > t_far) return false;
    }

    /* Z slab */
    if (rdz > -8 && rdz < 8) {
        if (roz < pedestal.min_z || roz > pedestal.max_z) return false;
    } else {
        int8_t sgn = -1;
        int16_t inv = inv_rd ? inv_rd->z : ((rdz > 512 || rdz < -512) ? fp_div(FP_ONE, rdz) : 0);
        if (inv != 0) {
            t0 = fp_mul_sat((int16_t)(pedestal.min_z - roz), inv);
            t1 = fp_mul_sat((int16_t)(pedestal.max_z - roz), inv);
        } else {
            t0 = fp_div((int16_t)(pedestal.min_z - roz), rdz);
            t1 = fp_div((int16_t)(pedestal.max_z - roz), rdz);
        }
        if (t0 > t1) { tmp = t0; t0 = t1; t1 = tmp; sgn = 1; }
        if (t0 > t_near) { t_near = t0; hit_axis = 2; hit_sign = sgn; }
        if (t1 < t_far)  { t_far = t1; }
        if (t_near > t_far) return false;
    }

    if (hit_axis < 0 || t_near <= FP_TMIN || t_near >= max_t) {
        return false;
    }

    *out_t = t_near;
    out_n->x = (hit_axis == 0) ? (int16_t)(hit_sign * FP_ONE) : 0;
    out_n->y = (hit_axis == 1) ? (int16_t)(hit_sign * FP_ONE) : 0;
    out_n->z = (hit_axis == 2) ? (int16_t)(hit_sign * FP_ONE) : 0;
    *out_axis_norm = (int8_t)((hit_axis + 1) * hit_sign);
    return true;
}

/* Exact sphere intersection test returning hit distance t (or 0 if miss) */
static int16_t intersect_sphere(const sphere_t *sp, const vec3_t *ro,
                                const vec3_t *rd, int16_t max_t) {
    vec3_t oc;
    int16_t r = sp->radius;
    int16_t neg_r = (int16_t)(-r);
    oc.x = (int16_t)(ro->x - sp->cx);
    if ((oc.x < neg_r && rd->x <= 0) || (oc.x > r && rd->x >= 0)) return 0;
    oc.y = (int16_t)(ro->y - sp->cy);
    if ((oc.y < neg_r && rd->y <= 0) || (oc.y > r && rd->y >= 0)) return 0;
    oc.z = (int16_t)(ro->z - sp->cz);
    if ((oc.z < neg_r && rd->z <= 0) || (oc.z > r && rd->z >= 0)) return 0;

    int16_t b = vec3_dot(&oc, rd);
    if (sp->mat_type != MAT_GLASS && b >= 0) {
        return 0;
    }
    if ((int16_t)((int16_t)(-b) - r) >= max_t) {
        return 0;
    }

    int16_t s = sphere_disc_sqrt(&oc, b, sp->r2_hi, sp->r2_lo);
    if (s < 0) {
        return 0;
    }

    int16_t t = (int16_t)(-b - s);
    if (t <= FP_TMIN) {
        t = (int16_t)(-b + s);
    }
    if (t > FP_TMIN && t < max_t) {
        return t;
    }
    return 0;
}

/* Cached-origin sphere intersection test for primary rays */
static int16_t intersect_sphere_prim(uint16_t idx, const vec3_t *rd, int16_t max_t) {
    const sphere_t *sp = &spheres[idx];
    const vec3_t *oc = &prim_cache.oc[idx];
    int16_t r = sp->radius;
    int16_t neg_r = (int16_t)(-r);
    if ((oc->x < neg_r && rd->x <= 0) || (oc->x > r && rd->x >= 0)) return 0;
    if ((oc->y < neg_r && rd->y <= 0) || (oc->y > r && rd->y >= 0)) return 0;
    if ((oc->z < neg_r && rd->z <= 0) || (oc->z > r && rd->z >= 0)) return 0;

    int16_t b = vec3_dot(oc, rd);
    if (sp->mat_type != MAT_GLASS && b >= 0) {
        return 0;
    }
    if ((int16_t)((int16_t)(-b) - r) >= max_t) {
        return 0;
    }

    int16_t s = sphere_disc_cached_sqrt(b, prim_cache.c_hi[idx], prim_cache.c_lo[idx]);
    if (s < 0) {
        return 0;
    }

    int16_t t = (int16_t)(-b - s);
    if (t <= FP_TMIN) {
        t = (int16_t)(-b + s);
    }
    if (t > FP_TMIN && t < max_t) {
        return t;
    }
    return 0;
}

static bool trace_scene(const vec3_t *ro, const vec3_t *rd, hit_t *hit, bool is_primary) {
    int16_t best_t = FP_INF;
    int8_t hit_kind = -1; /* 0..3 = sphere, 10 = pedestal, 20..25 = room, 30 = light */
    vec3_t box_n;
    int8_t box_an = 0;
    uint16_t i;

    /* 1. Test spheres */
    if (is_primary) {
        for (i = 0u; i < NUM_SPHERES; i++) {
            int16_t t = intersect_sphere_prim(i, rd, best_t);
            if (t > 0) {
                best_t = t;
                hit_kind = (int8_t)i;
            }
        }
    } else {
        for (i = 0u; i < NUM_SPHERES; i++) {
            int16_t t = intersect_sphere(&spheres[i], ro, rd, best_t);
            if (t > 0) {
                best_t = t;
                hit_kind = (int8_t)i;
            }
        }
    }

    /* Precompute 1/rd once for shared use across pedestal AABB + 3 room planes + light */
    vec3_t inv_rd;
    inv_rd.x = (rd->x > 512 || rd->x < -512) ? fp_div(FP_ONE, rd->x) : 0;
    inv_rd.y = (rd->y > 512 || rd->y < -512) ? fp_div(FP_ONE, rd->y) : 0;
    inv_rd.z = (rd->z > 512 || rd->z < -512) ? fp_div(FP_ONE, rd->z) : 0;

    /* 2. Test matte pedestal AABB */
    {
        int16_t bt;
        if (intersect_aabb(ro, rd, &inv_rd, best_t, &bt, &box_n, &box_an)) {
            best_t = bt;
            hit_kind = 10;
        }
    }

    /* 3. Test the 3 forward room planes + ceiling area light */
    if (rd->x < -8) {
        int16_t dx = (int16_t)(ROOM_MIN_X - ro->x);
        int16_t t = (inv_rd.x != 0) ? fp_mul_sat(dx, inv_rd.x) : fp_div(dx, rd->x);
        if (t > FP_TMIN && t < best_t) { best_t = t; hit_kind = 20; }
    } else if (rd->x > 8) {
        int16_t dx = (int16_t)(ROOM_MAX_X - ro->x);
        int16_t t = (inv_rd.x != 0) ? fp_mul_sat(dx, inv_rd.x) : fp_div(dx, rd->x);
        if (t > FP_TMIN && t < best_t) { best_t = t; hit_kind = 21; }
    }

    if (rd->y < -8) {
        int16_t dy = (int16_t)(ROOM_MIN_Y - ro->y);
        int16_t t = (inv_rd.y != 0) ? fp_mul_sat(dy, inv_rd.y) : fp_div(dy, rd->y);
        if (t > FP_TMIN && t < best_t) { best_t = t; hit_kind = 22; }
    } else if (rd->y > 8) {
        int16_t dyl = (int16_t)(LIGHT_Y - ro->y);
        int16_t tl = (inv_rd.y != 0) ? fp_mul_sat(dyl, inv_rd.y) : fp_div(dyl, rd->y);
        bool hit_light = false;
        if (tl > FP_TMIN && tl < best_t) {
            int16_t hx = (int16_t)(ro->x + fp_mul(tl, rd->x));
            int16_t hz = (int16_t)(ro->z + fp_mul(tl, rd->z));
            if (hx >= -LIGHT_HALF_X && hx <= LIGHT_HALF_X &&
                hz >= -LIGHT_HALF_Z && hz <= LIGHT_HALF_Z) {
                best_t = tl;
                hit_kind = 30;
                hit_light = true;
            }
        }
        /* Ceiling (ROOM_MAX_Y > LIGHT_Y) can only beat best_t if !hit_light and tl < best_t */
        if (!hit_light && tl < best_t) {
            int16_t dyc = (int16_t)(ROOM_MAX_Y - ro->y);
            int16_t tc = (inv_rd.y != 0) ? fp_mul_sat(dyc, inv_rd.y) : fp_div(dyc, rd->y);
            if (tc > FP_TMIN && tc < best_t) { best_t = tc; hit_kind = 23; }
        }
    }

    if (rd->z < -8) {
        int16_t dz = (int16_t)(ROOM_MIN_Z - ro->z);
        int16_t t = (inv_rd.z != 0) ? fp_mul_sat(dz, inv_rd.z) : fp_div(dz, rd->z);
        if (t > FP_TMIN && t < best_t) { best_t = t; hit_kind = 24; }
    } else if (rd->z > 8) {
        int16_t dz = (int16_t)(ROOM_MAX_Z - ro->z);
        int16_t t = (inv_rd.z != 0) ? fp_mul_sat(dz, inv_rd.z) : fp_div(dz, rd->z);
        if (t > FP_TMIN && t < best_t) { best_t = t; hit_kind = 25; }
    }

    if (hit_kind < 0) {
        return false;
    }

    hit->t = best_t;
    hit->pos.x = (int16_t)(ro->x + fp_mul(best_t, rd->x));
    hit->pos.y = (int16_t)(ro->y + fp_mul(best_t, rd->y));
    hit->pos.z = (int16_t)(ro->z + fp_mul(best_t, rd->z));
    hit->roughness = 0;

    if (hit_kind < (int8_t)NUM_SPHERES) {
        const sphere_t *sp = &spheres[hit_kind];
        hit->normal.x = fp_mul((int16_t)(hit->pos.x - sp->cx), sp->inv_radius);
        hit->normal.y = fp_mul((int16_t)(hit->pos.y - sp->cy), sp->inv_radius);
        hit->normal.z = fp_mul((int16_t)(hit->pos.z - sp->cz), sp->inv_radius);
        hit->mat_type = sp->mat_type;
        hit->axis_norm = 0;
        hit->albedo = sp->albedo;
        hit->roughness = sp->roughness;
    } else if (hit_kind == 10) {
        hit->normal = box_n;
        hit->mat_type = MAT_DIFFUSE;
        hit->axis_norm = box_an;
        hit->albedo = pedestal.albedo;
    } else if (hit_kind == 30) {
        hit->normal.x = 0;
        hit->normal.y = -FP_ONE;
        hit->normal.z = 0;
        hit->mat_type = MAT_LIGHT;
        hit->axis_norm = -2;
        hit->albedo = FP_ONE;
    } else {
        hit->mat_type = MAT_DIFFUSE;
        hit->normal.x = 0;
        hit->normal.y = 0;
        hit->normal.z = 0;
        switch (hit_kind) {
            case 20: hit->normal.x =  FP_ONE; hit->axis_norm =  1; hit->albedo = ALB_LEFT_WALL;  break;
            case 21: hit->normal.x = -FP_ONE; hit->axis_norm = -1; hit->albedo = ALB_RIGHT_WALL; break;
            case 22: hit->normal.y =  FP_ONE; hit->axis_norm =  2; hit->albedo = ALB_FLOOR;      break;
            case 23: hit->normal.y = -FP_ONE; hit->axis_norm = -2; hit->albedo = ALB_CEILING;    break;
            case 24: hit->normal.z =  FP_ONE; hit->axis_norm =  3; hit->albedo = ALB_BACK_WALL;  break;
            default: hit->normal.z = -FP_ONE; hit->axis_norm = -3; hit->albedo = ALB_FRONT_WALL; break;
        }
    }
    return true;
}

/*
 * Shadow ray transmittance in Q4.12 (0 = fully occluded, 4096 = clear).
 * Opaque objects block light completely (0). Dielectric glass transmits
 * Fresnel-modulated caustic light: dark grazing rims, bright focused core.
 */
static uint16_t trace_shadow(const vec3_t *ro, const vec3_t *rd, int16_t max_t) {
    uint16_t trans = FP_ONE;
    uint16_t i;
    int16_t bt;
    vec3_t bn;
    int8_t ban;

    if (intersect_aabb(ro, rd, 0, max_t, &bt, &bn, &ban)) {
        return 0u;
    }

    for (i = 0u; i < NUM_SPHERES; i++) {
        const sphere_t *sp = &spheres[i];
        int16_t t = intersect_sphere(sp, ro, rd, max_t);
        if (t > 0) {
            if (sp->mat_type != MAT_GLASS) {
                return 0u;
            }
            vec3_t hp, gn;
            hp.x = (int16_t)(ro->x + fp_mul(t, rd->x));
            hp.y = (int16_t)(ro->y + fp_mul(t, rd->y));
            hp.z = (int16_t)(ro->z + fp_mul(t, rd->z));
            gn.x = fp_mul((int16_t)(hp.x - sp->cx), sp->inv_radius);
            gn.y = fp_mul((int16_t)(hp.y - sp->cy), sp->inv_radius);
            gn.z = fp_mul((int16_t)(hp.z - sp->cz), sp->inv_radius);
            int16_t nd = vec3_dot(rd, &gn);
            if (nd < 0) nd = (int16_t)(-nd);
            uint16_t c2 = (uint16_t)fp_mul(nd, nd);
            uint16_t caustic = (uint16_t)(384u + ufp_mul(c2, 2688u));
            trans = ufp_mul(trans, caustic);
        }
    }
    return trans;
}

/* -------------------------------------------------------------------------
 * Monte Carlo Path Tracer (Bounded N Bounces + Next Event Estimation)
 * ------------------------------------------------------------------------- */
/* Unbiased Russian Roulette path termination (bounce >= 2, zero division):
 * Caps max weight amplification at 8x (p >= 0.125) to avoid indirect fireflies. */
static inline bool rr_survive(uint16_t *tp, uint8_t bounce) {
    uint16_t t = *tp;
    if (t < 32u) return false;
    if (bounce >= 2u && t < 3686u) {
        if (t < 512u) {
            if (rand_q12() >= 512u) return false;
            *tp = (uint16_t)(t << 3);
        } else {
            if (rand_q12() >= t) return false;
            *tp = FP_ONE;
        }
    }
    return true;
}

static uint16_t trace_path(const vec3_t *init_ro, const vec3_t *init_rd,
                           uint8_t max_bounces) {
    vec3_t ro = *init_ro;
    vec3_t rd = *init_rd;
    uint16_t rad_hi = 0u;
    uint16_t rad_lo = 0u;
    uint16_t throughput = FP_ONE;
    bool specular_bounce = true;
    bool seen_diffuse = false;
    uint8_t bounce;

    for (bounce = 0u; bounce <= max_bounces; bounce++) {
        hit_t hit;
        if (!trace_scene(&ro, &rd, &hit, bounce == 0u)) {
            break;
        }

        /* 1. Emissive ceiling area light */
        if (hit.mat_type == MAT_LIGHT) {
            if (specular_bounce && rd.y > 0) {
                /* Clamp indirect specular-after-diffuse caustic hits to suppress fireflies */
                uint16_t le = seen_diffuse ? INDIRECT_EMIT : LIGHT_EMIT;
                uint16_t emit = ufp_mul(throughput, le);
                ADD32(rad_hi, rad_lo, 0u, emit);
            }
            break;
        }

        if (bounce == max_bounces && hit.mat_type != MAT_DIFFUSE) {
            break;
        }

        /* 2. Matte Lambertian Diffuse Surface */
        if (hit.mat_type == MAT_DIFFUSE) {
            vec3_t n = hit.normal;
            int8_t an = hit.axis_norm;
            int16_t rdn = (an != 0) ? axis_dot(&rd, an) : vec3_dot(&rd, &n);
            if (rdn > 0) {
                n.x = (int16_t)(-n.x);
                n.y = (int16_t)(-n.y);
                n.z = (int16_t)(-n.z);
                an = (int8_t)(-an);
            }

            /* Offset by n/512 (~0.002 units) without 16-bit multiplication overflow */
            vec3_t p_off;
            p_off.x = (int16_t)(hit.pos.x + (n.x >> 9));
            p_off.y = (int16_t)(hit.pos.y + (n.y >> 9));
            p_off.z = (int16_t)(hit.pos.z + (n.z >> 9));

            /* Next Event Estimation: sample a random point on the ceiling light */
            int16_t lx = fp_mul(rand_signed_q12(), LIGHT_HALF_X);
            int16_t lz = fp_mul(rand_signed_q12(), LIGHT_HALF_Z);
            vec3_t to_l;
            to_l.x = (int16_t)(lx - p_off.x);
            to_l.y = (int16_t)(LIGHT_Y - p_off.y);
            to_l.z = (int16_t)(lz - p_off.z);

            /* Reject back-facing samples BEFORE expensive normalization */
            if (to_l.y > 16 && ((an != 0) ? (axis_dot(&to_l, an) > 0) : (vec3_dot(&n, &to_l) >= -1))) {
                uint16_t d2_lo;
                uint16_t d2_hi = vec3_len2(&to_l, &d2_lo);
                uint16_t d2_q10 = (uint16_t)((d2_hi << 2) | (d2_lo >> 14));
                vec3_t wi;
                uint16_t dist;

                if (d2_hi >= 1u) {
                    /* Fast path (dist >= 256): direct rsqrt LUT gives both inv and dist! */
                    uint16_t inv = rsqrt32_inv(d2_hi, d2_lo);
                    uint16_t ax = (to_l.x < 0) ? (uint16_t)(0u - (uint16_t)to_l.x) : (uint16_t)to_l.x;
                    uint16_t az = (to_l.z < 0) ? (uint16_t)(0u - (uint16_t)to_l.z) : (uint16_t)to_l.z;
                    int16_t cx = (int16_t)ufp_mul(ax, inv);
                    int16_t cz = (int16_t)ufp_mul(az, inv);
                    wi.x = (to_l.x < 0) ? (int16_t)(-cx) : cx;
                    wi.y = (int16_t)ufp_mul((uint16_t)to_l.y, inv);
                    wi.z = (to_l.z < 0) ? (int16_t)(-cz) : cz;
                    dist = mul_q10_inv(d2_q10, inv);
                } else {
                    dist = isqrt32(0u, d2_lo);
                    if (dist <= 32u) {
                        dist = 0u;
                    } else {
                        wi = to_l;
                        vec3_normalize(&wi);
                    }
                }

                if (dist > 32u) {
                    int16_t cos_s = (an != 0) ? axis_dot(&wi, an) : vec3_dot(&n, &wi);
                    int16_t cos_l = wi.y; /* dot((0,-1,0), -wi) = wi.y */
                    if (cos_s > 0 && cos_l > 0) {
                        int16_t shadow_t = (int16_t)(dist - 24u);
                        uint16_t vis = trace_shadow(&p_off, &wi, shadow_t);
                        if (vis > 0u) {
                            if (d2_q10 < 256u) d2_q10 = 256u;
                            uint16_t cprod = (uint16_t)fp_mul(cos_s, cos_l);
                            uint16_t geom = udiv32_16(cprod >> 6, (uint16_t)(cprod << 10), d2_q10);
                            if (geom > 12288u) geom = 12288u;

                            uint16_t dl = ufp_mul(hit.albedo, LIGHT_POWER);
                            dl = ufp_mul(dl, geom);
                            dl = ufp_mul(dl, vis);
                            dl = ufp_mul(dl, throughput);
                            ADD32(rad_hi, rad_lo, 0u, dl);
                        }
                    }
                }
            }

            if (bounce == max_bounces) {
                break;
            }

            throughput = ufp_mul(throughput, hit.albedo);
            if (!rr_survive(&throughput, bounce)) {
                break;
            }
            ro = p_off;
            sample_cosine_hemisphere(&n, an, &rd);
            specular_bounce = false;
            seen_diffuse = true;
            continue;
        }

        /* 3. Mirror / Brushed Metal Surface */
        if (hit.mat_type == MAT_METAL) {
            vec3_t n = hit.normal;
            int16_t dn = vec3_dot(&rd, &n);
            if (dn > 0) {
                n.x = (int16_t)(-n.x);
                n.y = (int16_t)(-n.y);
                n.z = (int16_t)(-n.z);
                dn = (int16_t)(-dn);
            }
            int16_t two_dn = (int16_t)(dn << 1);
            vec3_t refl;
            refl.x = (int16_t)(rd.x - fp_mul(two_dn, n.x));
            refl.y = (int16_t)(rd.y - fp_mul(two_dn, n.y));
            refl.z = (int16_t)(rd.z - fp_mul(two_dn, n.z));

            if (hit.roughness > 0) {
                vec3_t fuzz;
                rand_in_unit_sphere(&fuzz);
                refl.x = (int16_t)(refl.x + fp_mul(hit.roughness, fuzz.x));
                refl.y = (int16_t)(refl.y + fp_mul(hit.roughness, fuzz.y));
                refl.z = (int16_t)(refl.z + fp_mul(hit.roughness, fuzz.z));
                vec3_normalize(&refl);
                if (vec3_dot(&refl, &n) <= 0) {
                    break;
                }
            } else {
                vec3_normalize(&refl);
            }

            throughput = ufp_mul(throughput, hit.albedo);
            if (!rr_survive(&throughput, bounce)) {
                break;
            }
            ro.x = (int16_t)(hit.pos.x + (n.x >> 9));
            ro.y = (int16_t)(hit.pos.y + (n.y >> 9));
            ro.z = (int16_t)(hit.pos.z + (n.z >> 9));
            rd = refl;
            specular_bounce = true;
            continue;
        }

        /* 4. Dielectric Glass Surface (Snell + Schlick Fresnel + TIR) */
        if (hit.mat_type == MAT_GLASS) {
            vec3_t n = hit.normal;
            int16_t dn = vec3_dot(&rd, &n);
            bool front_face = (dn < 0);
            int16_t eta, eta2, cos_i;

            if (front_face) {
                eta = GLASS_ETA_IN;
                eta2 = GLASS_ETA2_IN;
                cos_i = (int16_t)(-dn);
            } else {
                n.x = (int16_t)(-n.x);
                n.y = (int16_t)(-n.y);
                n.z = (int16_t)(-n.z);
                eta = GLASS_ETA_OUT;
                eta2 = GLASS_ETA2_OUT;
                cos_i = dn;
            }
            if (cos_i > FP_ONE) cos_i = FP_ONE;
            if (cos_i < 0) cos_i = 0;

            int16_t cos2_i = fp_mul(cos_i, cos_i);
            int16_t sin2_i = (int16_t)(FP_ONE - cos2_i);
            if (sin2_i < 0) sin2_i = 0;
            int16_t sin2_t = fp_mul(eta2, sin2_i);

            int16_t m = (int16_t)(FP_ONE - cos_i);
            int16_t m2 = fp_mul(m, m);
            int16_t m5 = fp_mul(fp_mul(m2, m2), m);
            uint16_t r_prob = (uint16_t)(GLASS_R0 + fp_mul((int16_t)(FP_ONE - GLASS_R0), m5));

            throughput = ufp_mul(throughput, hit.albedo);
            if (!rr_survive(&throughput, bounce)) {
                break;
            }

            if (sin2_t >= FP_ONE || rand_q12() < r_prob) {
                int16_t two_ci = (int16_t)(cos_i << 1);
                rd.x = (int16_t)(rd.x + fp_mul(two_ci, n.x));
                rd.y = (int16_t)(rd.y + fp_mul(two_ci, n.y));
                rd.z = (int16_t)(rd.z + fp_mul(two_ci, n.z));
                vec3_normalize(&rd);
                ro.x = (int16_t)(hit.pos.x + (n.x >> 9));
                ro.y = (int16_t)(hit.pos.y + (n.y >> 9));
                ro.z = (int16_t)(hit.pos.z + (n.z >> 9));
            } else {
                uint16_t cos2_t_q12 = (uint16_t)(FP_ONE - sin2_t);
                int16_t cos_t = (int16_t)isqrt32(cos2_t_q12 >> 4, (uint16_t)(cos2_t_q12 << 12));
                int16_t k = (int16_t)(fp_mul(eta, cos_i) - cos_t);

                rd.x = (int16_t)(fp_mul(eta, rd.x) + fp_mul(k, n.x));
                rd.y = (int16_t)(fp_mul(eta, rd.y) + fp_mul(k, n.y));
                rd.z = (int16_t)(fp_mul(eta, rd.z) + fp_mul(k, n.z));
                vec3_normalize(&rd);
                ro.x = (int16_t)(hit.pos.x - (n.x >> 9));
                ro.y = (int16_t)(hit.pos.y - (n.y >> 9));
                ro.z = (int16_t)(hit.pos.z - (n.z >> 9));
            }
            specular_bounce = true;
            continue;
        }

        break;
    }

    if (rad_hi != 0u) return 0xFFFFu;
    return rad_lo;
}

/* -------------------------------------------------------------------------
 * Tone Mapping, Gamma 2.0 & Dithering
 * ------------------------------------------------------------------------- */
#define DITHER_BAYER  0u
#define DITHER_FS     1u
#define DITHER_NONE   2u

static uint8_t scanline_buf[160];       /* 320 pixels at 4bpp */
static int16_t fs_err_cur[320];         /* Floyd-Steinberg current row error */
static int16_t fs_err_nxt[320];         /* Floyd-Steinberg next row error */

/* Convert linear HDR radiance (unsigned Q4.12) to sRGB [0..4095] (Q4.12) */
static uint16_t tonemap_srgb(uint16_t lin_q12) {
    if (lin_q12 == 0u) return 0u;
    /* Reinhard with exposure E = 1.6: L_tm = L / (0.625 + L) = (L << 12) / (2560 + L) */
    uint16_t denom = (uint16_t)(2560u + lin_q12);
    if (denom < lin_q12) {
        return 4032u;
    }
    uint16_t tm = udiv32_16(lin_q12 >> 4, (uint16_t)(lin_q12 << 12), denom);
    if (tm > 4095u) tm = 4095u;
    uint16_t srgb = isqrt32(tm >> 4, (uint16_t)(tm << 12));
    if (srgb > 4095u) srgb = 4095u;
    return srgb;
}

static uint8_t quantize_pixel(uint16_t srgb_q12, uint16_t x, uint16_t y, uint8_t dither_mode) {
    int16_t val = (int16_t)(((uint16_t)(srgb_q12 >> 4)) * 15u);
    int16_t q;

    if (dither_mode == DITHER_BAYER) {
        uint8_t b = bayer4[((y & 3u) << 2) | (x & 3u)];
        int16_t offset = (int16_t)(((int16_t)b << 4) - 120);
        val = (int16_t)(val + offset);
        if (val < 0) val = 0;
        q = (int16_t)((val + 128) >> 8);
    } else if (dither_mode == DITHER_FS) {
        val = (int16_t)(val + fs_err_cur[x]);
        if (val < 0) val = 0;
        if (val > 3840) val = 3840;
        q = (int16_t)((val + 128) >> 8);
        if (q > 15) q = 15;
        int16_t err = (int16_t)(val - (q << 8));
        if (x + 1u < 320u) {
            fs_err_cur[x + 1u] = (int16_t)(fs_err_cur[x + 1u] + ((err * 7) >> 4));
            fs_err_nxt[x + 1u] = (int16_t)(fs_err_nxt[x + 1u] + (err >> 4));
        }
        if (x > 0u) {
            fs_err_nxt[x - 1u] = (int16_t)(fs_err_nxt[x - 1u] + ((err * 3) >> 4));
        }
        fs_err_nxt[x] = (int16_t)(fs_err_nxt[x] + ((err * 5) >> 4));
    } else {
        q = (int16_t)((val + 128) >> 8);
    }

    if (q < 0) q = 0;
    if (q > 15) q = 15;
    return (uint8_t)q;
}

/* -------------------------------------------------------------------------
 * Camera Setup & Full 320x240 Scanline Renderer
 * ------------------------------------------------------------------------- */
typedef struct {
    vec3_t origin;
    vec3_t forward;
    vec3_t right;
    vec3_t up;
} camera_t;

static void build_camera(uint8_t view_idx, camera_t *cam) {
    if (view_idx == 0u) {
        /* View 0: Classic symmetric Cornell Box front view */
        cam->origin.x = 0;
        cam->origin.y = 0;
        cam->origin.z = 10445; /* +2.55 */

        cam->right.x = FP_ONE; cam->right.y = 0;      cam->right.z = 0;
        cam->up.x    = 0;      cam->up.y    = FP_ONE; cam->up.z    = 0;
        cam->forward.x = 0;    cam->forward.y = 0;    cam->forward.z = -FP_ONE;
    } else {
        /* View 1: Slightly elevated 3/4 view looking down into the Cornell Box */
        cam->origin.x = -1229; /* -0.30 */
        cam->origin.y =  1147; /* +0.28 */
        cam->origin.z = 10240; /* +2.50 */

        cam->forward.x =  1393;
        cam->forward.y = -2048;
        cam->forward.z = -10854;
        vec3_normalize(&cam->forward);

        cam->right.x = (int16_t)(-cam->forward.z);
        cam->right.y = 0;
        cam->right.z = cam->forward.x;
        vec3_normalize(&cam->right);

        cam->up.x = (int16_t)(fp_mul(cam->right.y, cam->forward.z) - fp_mul(cam->right.z, cam->forward.y));
        cam->up.y = (int16_t)(fp_mul(cam->right.z, cam->forward.x) - fp_mul(cam->right.x, cam->forward.z));
        cam->up.z = (int16_t)(fp_mul(cam->right.x, cam->forward.y) - fp_mul(cam->right.y, cam->forward.x));
        vec3_normalize(&cam->up);
    }
}

#define CAM_FOCAL     7578  /* 1.85 */
#define CAM_PIX_STEP  34    /* ~2.0 / 240 in Q4.12 (exact square pixels!) */

typedef struct {
    uint8_t spp;
    uint8_t max_bounces;
    uint8_t dither_mode;
    uint8_t view_idx;
} render_cfg_t;

static uint16_t prev_pad = 0u;

static bool poll_controls(render_cfg_t *cfg) {
    uint16_t pad = c16_pad1();
    uint16_t pressed = (uint16_t)(pad & (uint16_t)(~prev_pad));
    prev_pad = pad;

    if (pressed & C16_BTN_A) {
        switch (cfg->spp) {
            case 8u:  cfg->spp = 16u; break;
            case 16u: cfg->spp = 1u;  break;
            case 1u:  cfg->spp = 2u;  break;
            case 2u:  cfg->spp = 4u;  break;
            default:  cfg->spp = 8u;  break;
        }
        return true;
    }
    if (pressed & C16_BTN_B) {
        switch (cfg->max_bounces) {
            case 5u: cfg->max_bounces = 8u; break;
            case 8u: cfg->max_bounces = 1u; break;
            case 1u: cfg->max_bounces = 3u; break;
            default: cfg->max_bounces = 5u; break;
        }
        return true;
    }
    if (pressed & C16_BTN_SELECT) {
        cfg->dither_mode = (uint8_t)((cfg->dither_mode + 1u) % 3u);
        return true;
    }
    if (pressed & C16_BTN_START) {
        cfg->view_idx = (uint8_t)(cfg->view_idx ^ 1u);
        return true;
    }
    return false;
}

/* Coarse 1-SPP progressive preview pass (block_size = 8, 4, or 2) drawn via
 * Chip16 v2.0 hardware RECT fills (overwrites FG including shade 0 cleanly). */
static void render_preview_pass(const render_cfg_t *cfg, const camera_t *cam,
                                const vec3_t *fwd_f, uint8_t block_size,
                                uint8_t blk_shift) {
    uint16_t bx, by;
    int16_t half_off = (int16_t)(((uint16_t)block_size * CAM_PIX_STEP) >> 1);

    c16_spr((uint8_t)(block_size >> 1), block_size);

    for (by = 0u; by < 240u; by = (uint16_t)(by + block_size)) {
        int16_t v = (int16_t)((120 - (int16_t)by) * CAM_PIX_STEP - half_off);
        uint16_t gy = by >> blk_shift;

        for (bx = 0u; bx < 320u; bx = (uint16_t)(bx + block_size)) {
            int16_t u = (int16_t)(((int16_t)bx - 160) * CAM_PIX_STEP + half_off);
            vec3_t rd;
            if (cfg->view_idx == 0u) {
                rd.x = u;
                rd.y = v;
                rd.z = -CAM_FOCAL;
            } else {
                rd.x = (int16_t)(fwd_f->x + fp_mul(cam->right.x, u) + fp_mul(cam->up.x, v));
                rd.y = (int16_t)(fwd_f->y + fp_mul(cam->right.y, u) + fp_mul(cam->up.y, v));
                rd.z = (int16_t)(fwd_f->z + fp_mul(cam->right.z, u) + fp_mul(cam->up.z, v));
            }
            vec3_normalize(&rd);

            uint16_t rad = trace_path(&cam->origin, &rd, cfg->max_bounces);
            uint16_t srgb = tonemap_srgb(rad);
            uint8_t shade = quantize_pixel(srgb, bx >> blk_shift, gy, DITHER_BAYER);
            c16_rect((int16_t)bx, (int16_t)by, shade);
        }
    }
}

static bool render_frame(render_cfg_t *cfg) {
    camera_t cam;
    uint16_t x, y;
    uint8_t s;

    build_camera(cfg->view_idx, &cam);
    init_prim_sphere_cache(&cam.origin);

    c16_cls();
    c16_bgc(0);
    c16_flip(0, 0);

    vec3_t fwd_f;
    fwd_f.x = fp_mul(cam.forward.x, CAM_FOCAL);
    fwd_f.y = fp_mul(cam.forward.y, CAM_FOCAL);
    fwd_f.z = fp_mul(cam.forward.z, CAM_FOCAL);

    /* Progressive coarse-to-fine preview passes: 8x8 -> 4x4 -> 2x2 (1 SPP) */
    {
        uint8_t blk = 8u;
        uint8_t blk_shift = 3u;
        while (blk >= 2u) {
            render_preview_pass(cfg, &cam, &fwd_f, blk, blk_shift);
            c16_vblnk();
            if (poll_controls(cfg)) {
                return false;
            }
            blk >>= 1;
            blk_shift--;
        }
    }

    c16_spr(160, 1);

    for (x = 0u; x < 320u; x++) {
        fs_err_cur[x] = 0;
        fs_err_nxt[x] = 0;
    }

    uint8_t gx = 1u, gy = 1u, spp_shift = 0u;
    if (cfg->spp == 4u)       { gx = 2u; gy = 2u; spp_shift = 2u; }
    else if (cfg->spp == 8u)  { gx = 2u; gy = 4u; spp_shift = 3u; }
    else if (cfg->spp == 16u) { gx = 4u; gy = 4u; spp_shift = 4u; }
    else if (cfg->spp == 2u)  { gx = 2u; gy = 1u; spp_shift = 1u; }
    uint16_t step_x = (uint16_t)(CAM_PIX_STEP / gx);
    uint16_t step_y = (uint16_t)(CAM_PIX_STEP / gy);
    uint8_t gx_mask = (uint8_t)(gx - 1u);
    uint8_t gx_shift = (gx == 4u) ? 2u : (gx == 2u ? 1u : 0u);

    for (y = 0u; y < 240u; y++) {
        int16_t base_v = (int16_t)((120 - (int16_t)y) * CAM_PIX_STEP);

        if (cfg->dither_mode == DITHER_FS) {
            for (x = 0u; x < 320u; x++) {
                fs_err_nxt[x] = 0;
            }
        }

        for (x = 0u; x < 320u; x++) {
            int16_t base_u = (int16_t)(((int16_t)x - 160) * CAM_PIX_STEP);
            uint16_t sum_hi = 0u;
            uint16_t sum_lo = 0u;

            for (s = 0u; s < cfg->spp; s++) {
                int16_t jx, jy;
                if (cfg->spp == 1u) {
                    jx = CAM_PIX_STEP >> 1;
                    jy = CAM_PIX_STEP >> 1;
                } else {
                    uint16_t sx = (uint16_t)(s & gx_mask);
                    uint16_t sy = (uint16_t)(s >> gx_shift);
                    uint16_t rx = rng_u16() >> 8;
                    uint16_t ry = rng_u16() >> 8;
                    jx = (int16_t)(sx * step_x + ((rx * step_x) >> 8));
                    jy = (int16_t)(sy * step_y + ((ry * step_y) >> 8));
                }

                int16_t u = (int16_t)(base_u + jx);
                int16_t v = (int16_t)(base_v - jy);

                vec3_t rd;
                if (cfg->view_idx == 0u) {
                    /* Axis-aligned camera fast path: right=(1,0,0), up=(0,1,0), fwd=(0,0,-f) */
                    rd.x = u;
                    rd.y = v;
                    rd.z = -CAM_FOCAL;
                } else {
                    rd.x = (int16_t)(fwd_f.x + fp_mul(cam.right.x, u) + fp_mul(cam.up.x, v));
                    rd.y = (int16_t)(fwd_f.y + fp_mul(cam.right.y, u) + fp_mul(cam.up.y, v));
                    rd.z = (int16_t)(fwd_f.z + fp_mul(cam.right.z, u) + fp_mul(cam.up.z, v));
                }
                vec3_normalize(&rd);

                uint16_t sample_r = trace_path(&cam.origin, &rd, cfg->max_bounces);
                ADD32(sum_hi, sum_lo, 0u, sample_r);
            }

            uint16_t avg_rad;
            if (spp_shift == 0u) {
                avg_rad = (sum_hi != 0u) ? 0xFFFFu : sum_lo;
            } else if (sum_hi >= (uint16_t)(1u << spp_shift)) {
                avg_rad = 0xFFFFu;
            } else {
                avg_rad = (uint16_t)((sum_hi << (16u - spp_shift)) | (sum_lo >> spp_shift));
            }
            uint16_t srgb = tonemap_srgb(avg_rad);
            uint8_t shade = quantize_pixel(srgb, x, y, cfg->dither_mode);

            uint16_t byte_idx = x >> 1;
            if ((x & 1u) == 0u) {
                scanline_buf[byte_idx] = (uint8_t)(shade << 4);
            } else {
                scanline_buf[byte_idx] |= shade;
            }
        }

        /* Erase preview pixels on this scanline so shade 0 (transparent) shows BG=0 cleanly */
        c16_rect(0, (int16_t)y, 0);
        c16_drw(0, (int16_t)y, scanline_buf);
        c16_vblnk();

        if (cfg->dither_mode == DITHER_FS) {
            for (x = 0u; x < 320u; x++) {
                fs_err_cur[x] = fs_err_nxt[x];
            }
        }

        if (poll_controls(cfg)) {
            return false;
        }
    }

    /* Soft completion chime */
    c16_sng(C16_SNG_AD(1, 6), C16_SNG_VTSR(6, C16_WAVE_TRIANGLE, 2, 6));
    c16_snp(880, 140);
    return true;
}

int main(void) {
    render_cfg_t cfg;
    cfg.spp = 8u;
    cfg.max_bounces = 5u;
    cfg.dither_mode = DITHER_BAYER;
    cfg.view_idx = 0u;

    c16_pal(gray_palette);
    c16_bgc(0);
    init_scene();

    for (;;) {
        bool completed = render_frame(&cfg);
        if (completed) {
            for (;;) {
                c16_vblnk();
                if (poll_controls(&cfg)) {
                    break;
                }
            }
        }
    }
    return 0;
}
