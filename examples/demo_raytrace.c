/*
 * PATH-16 — Offline Grayscale Monte Carlo Path Tracer for Chip16
 * Written in C99 and compiled with cc16 (-O2).
 *
 * Renders a 320x240 grayscale Cornell Box scanline-by-scanline using pure
 * 16-bit integer + register-scalar 32-bit Q4.12 fixed-point arithmetic (zero
 * FPU, zero textures, fits comfortably inside Chip16's 64 KB RAM).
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
 * Register-Scalar 32-bit & Q4.12 Fixed-Point Math (1.0 = 4096)
 *
 * Keeping 32-bit values in scalar (hi, lo) pairs allows cc16's mem2reg &
 * register allocator to keep intermediates in Chip16 registers R0..RE with
 * zero stack struct copies.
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

/* Exact 16x16 -> 32 unsigned multiply into scalar (hi, lo) */
#define UMUL16(a_expr, b_expr, out_hi, out_lo) do {                           \
    uint16_t _ua = (uint16_t)(a_expr);                                        \
    uint16_t _ub = (uint16_t)(b_expr);                                        \
    uint16_t _a0 = _ua & 0xFFu;                                               \
    uint16_t _a1 = _ua >> 8;                                                  \
    uint16_t _b0 = _ub & 0xFFu;                                               \
    uint16_t _b1 = _ub >> 8;                                                  \
    uint16_t _p00 = (uint16_t)(_a0 * _b0);                                    \
    uint16_t _p01 = (uint16_t)(_a0 * _b1);                                    \
    uint16_t _p10 = (uint16_t)(_a1 * _b0);                                    \
    uint16_t _p11 = (uint16_t)(_a1 * _b1);                                    \
    uint16_t _mid = (uint16_t)((_p00 >> 8) + (_p01 & 0xFFu) + (_p10 & 0xFFu));\
    (out_lo) = (uint16_t)((_p00 & 0xFFu) | (_mid << 8));                      \
    (out_hi) = (uint16_t)(_p11 + (_p01 >> 8) + (_p10 >> 8) + (_mid >> 8));    \
} while (0)

/* Exact 16x16 -> 32 signed multiply into two's-complement scalar (hi, lo) */
#define SMUL16(a_expr, b_expr, out_hi, out_lo) do {                           \
    int16_t _sa = (int16_t)(a_expr);                                          \
    int16_t _sb = (int16_t)(b_expr);                                          \
    uint16_t _ma = (_sa < 0) ? (uint16_t)(0u - (uint16_t)_sa) : (uint16_t)_sa;\
    uint16_t _mb = (_sb < 0) ? (uint16_t)(0u - (uint16_t)_sb) : (uint16_t)_sb;\
    uint16_t _hi, _lo;                                                        \
    UMUL16(_ma, _mb, _hi, _lo);                                               \
    if ((int16_t)(_sa ^ _sb) < 0) {                                           \
        uint16_t _nlo = (uint16_t)(0u - _lo);                                 \
        uint16_t _nhi = (uint16_t)(0u - _hi - (_lo != 0u ? 1u : 0u));         \
        (out_lo) = _nlo;                                                      \
        (out_hi) = _nhi;                                                      \
    } else {                                                                  \
        (out_lo) = _lo;                                                       \
        (out_hi) = _hi;                                                       \
    }                                                                         \
} while (0)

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

/* Signed Q4.12 multiply: round((a * b) / 4096) */
static int16_t fp_mul(int16_t a, int16_t b) {
    uint16_t ua = (a < 0) ? (uint16_t)(0u - (uint16_t)a) : (uint16_t)a;
    uint16_t ub = (b < 0) ? (uint16_t)(0u - (uint16_t)b) : (uint16_t)b;
    uint16_t hi, lo;
    UMUL16(ua, ub, hi, lo);
    uint16_t rlo = (uint16_t)(lo + 2048u);
    uint16_t rhi = (uint16_t)(hi + (rlo < lo ? 1u : 0u));
    uint16_t mag = (uint16_t)((rhi << 4) | (rlo >> 12));
    if ((int16_t)(a ^ b) < 0) {
        return (int16_t)(0u - mag);
    }
    return (int16_t)mag;
}

/* Unsigned Q4.12 multiply: (a * b + 2048) >> 12, range [0..15.999] */
static uint16_t ufp_mul(uint16_t a, uint16_t b) {
    uint16_t hi, lo;
    UMUL16(a, b, hi, lo);
    uint16_t rlo = (uint16_t)(lo + 2048u);
    uint16_t rhi = (uint16_t)(hi + (rlo < lo ? 1u : 0u));
    if (rhi >= 4096u) return 0xFFFFu;
    return (uint16_t)((rhi << 4) | (rlo >> 12));
}

/* Unsigned 32 / 16 -> 16 restoring division (saturates to 0xFFFF) */
static uint16_t udiv32_16(uint16_t hi, uint16_t lo, uint16_t den) {
    uint16_t rem;
    uint16_t q;
    uint16_t i;
    if (den == 0u || hi >= den) {
        return 0xFFFFu;
    }
    rem = hi;
    q = lo;
    for (i = 0u; i < 16u; i++) {
        uint16_t carry = rem >> 15;
        rem = (uint16_t)((rem << 1) | (q >> 15));
        q = (uint16_t)(q << 1);
        if (carry || rem >= den) {
            rem = (uint16_t)(rem - den);
            q |= 1u;
        }
    }
    return q;
}

/* Signed Q4.12 divide: (num << 12) / den, clamped to [-32767, +32767].
 * Fast path for |den| <= 4096 uses 5 native 1-cycle signed DIV instructions. */
static int16_t fp_div(int16_t num, int16_t den) {
    uint16_t un;
    uint16_t ud;
    uint16_t q;
    if (den == 0) {
        return (num < 0) ? (int16_t)(-32767) : (int16_t)32767;
    }
    un = (num < 0) ? (uint16_t)(0u - (uint16_t)num) : (uint16_t)num;
    ud = (den < 0) ? (uint16_t)(0u - (uint16_t)den) : (uint16_t)den;
    if (un > 32767u) un = 32767u;

    if (ud <= 4096u) {
        int16_t sd = (int16_t)ud;
        int16_t q0 = (int16_t)un / sd;
        if (q0 >= 8) {
            q = 32767u;
        } else {
            int16_t r = (int16_t)((int16_t)un - (int16_t)(q0 * sd));
            int16_t t, q1, q2, q3, q4;

            t = (int16_t)(r << 3);
            q1 = t / sd;
            r = (int16_t)(t - (int16_t)(q1 * sd));

            t = (int16_t)(r << 3);
            q2 = t / sd;
            r = (int16_t)(t - (int16_t)(q2 * sd));

            t = (int16_t)(r << 3);
            q3 = t / sd;
            r = (int16_t)(t - (int16_t)(q3 * sd));

            t = (int16_t)(r << 3);
            q4 = t / sd;

            q = (uint16_t)(((uint16_t)q0 << 12) |
                           ((uint16_t)q1 << 9) |
                           ((uint16_t)q2 << 6) |
                           ((uint16_t)q3 << 3) |
                           (uint16_t)q4);
        }
    } else {
        q = udiv32_16(un >> 4, (uint16_t)(un << 12), ud);
        if (q > 32767u) q = 32767u;
    }

    if ((int16_t)(num ^ den) < 0) {
        return (int16_t)(0u - q);
    }
    return (int16_t)q;
}

/* Exact 32-bit unsigned integer square root (Q8.24 -> Q4.12) in registers */
static uint16_t isqrt32(uint16_t n_hi, uint16_t n_lo) {
    uint16_t res = 0u;
    uint16_t rem_lo = 0u;
    uint16_t rem_hi = 0u;
    uint16_t bit;

    for (bit = 0u; bit < 16u; bit++) {
        uint16_t top2 = n_hi >> 14;
        n_hi = (uint16_t)((n_hi << 2) | (n_lo >> 14));
        n_lo = (uint16_t)(n_lo << 2);

        rem_hi = (uint16_t)((rem_hi << 2) | (rem_lo >> 14));
        rem_lo = (uint16_t)((rem_lo << 2) | top2);

        uint16_t trial_lo = (uint16_t)((res << 2) | 1u);
        uint16_t trial_hi = (uint16_t)(res >> 14);

        res = (uint16_t)(res << 1);
        if (rem_hi > trial_hi || (rem_hi == trial_hi && rem_lo >= trial_lo)) {
            uint16_t borrow = (rem_lo < trial_lo) ? 1u : 0u;
            rem_lo = (uint16_t)(rem_lo - trial_lo);
            rem_hi = (uint16_t)(rem_hi - trial_hi - borrow);
            res |= 1u;
        }
    }
    return res;
}

/* Dot product returning Q4.12 with rounding (register-only 32-bit accumulation) */
static int16_t vec3_dot(const vec3_t *a, const vec3_t *b) {
    uint16_t hi, lo, thi, tlo;
    SMUL16(a->x, b->x, hi, lo);
    SMUL16(a->y, b->y, thi, tlo);
    ADD32(hi, lo, thi, tlo);
    SMUL16(a->z, b->z, thi, tlo);
    ADD32(hi, lo, thi, tlo);
    ADD32(hi, lo, 0u, 2048u);
    return (int16_t)((hi << 4) | (lo >> 12));
}

/* Normalize vector in place to Q4.12 unit length (4096) */
static void vec3_normalize(vec3_t *v) {
    int16_t vx = v->x;
    int16_t vy = v->y;
    int16_t vz = v->z;
    uint16_t hi, lo, thi, tlo, len;

    uint16_t ax = (vx < 0) ? (uint16_t)(0u - (uint16_t)vx) : (uint16_t)vx;
    uint16_t ay = (vy < 0) ? (uint16_t)(0u - (uint16_t)vy) : (uint16_t)vy;
    uint16_t az = (vz < 0) ? (uint16_t)(0u - (uint16_t)vz) : (uint16_t)vz;

    UMUL16(ax, ax, hi, lo);
    UMUL16(ay, ay, thi, tlo);
    ADD32(hi, lo, thi, tlo);
    UMUL16(az, az, thi, tlo);
    ADD32(hi, lo, thi, tlo);

    len = isqrt32(hi, lo);
    if (len == 0u) {
        v->x = 0;
        v->y = FP_ONE;
        v->z = 0;
        return;
    }
    if (len < 512u) {
        vx = (int16_t)(vx << 3);
        vy = (int16_t)(vy << 3);
        vz = (int16_t)(vz << 3);
        ax = (uint16_t)(ax << 3);
        ay = (uint16_t)(ay << 3);
        az = (uint16_t)(az << 3);
        UMUL16(ax, ax, hi, lo);
        UMUL16(ay, ay, thi, tlo);
        ADD32(hi, lo, thi, tlo);
        UMUL16(az, az, thi, tlo);
        ADD32(hi, lo, thi, tlo);
        len = isqrt32(hi, lo);
        if (len == 0u) {
            v->x = 0;
            v->y = FP_ONE;
            v->z = 0;
            return;
        }
    }

    if (len > 256u) {
        uint16_t inv = udiv32_16(0x0100u, 0x0000u, len);
        uint16_t rlo, rhi;
        int16_t n;

        UMUL16(ax, inv, hi, lo);
        rlo = (uint16_t)(lo + 2048u);
        rhi = (uint16_t)(hi + (rlo < lo ? 1u : 0u));
        n = (int16_t)((rhi << 4) | (rlo >> 12));
        v->x = (vx < 0) ? (int16_t)(-n) : n;

        UMUL16(ay, inv, hi, lo);
        rlo = (uint16_t)(lo + 2048u);
        rhi = (uint16_t)(hi + (rlo < lo ? 1u : 0u));
        n = (int16_t)((rhi << 4) | (rlo >> 12));
        v->y = (vy < 0) ? (int16_t)(-n) : n;

        UMUL16(az, inv, hi, lo);
        rlo = (uint16_t)(lo + 2048u);
        rhi = (uint16_t)(hi + (rlo < lo ? 1u : 0u));
        n = (int16_t)((rhi << 4) | (rlo >> 12));
        v->z = (vz < 0) ? (int16_t)(-n) : n;
    } else {
        v->x = fp_div(vx, (int16_t)len);
        v->y = fp_div(vy, (int16_t)len);
        v->z = fp_div(vz, (int16_t)len);
    }
}

/* -------------------------------------------------------------------------
 * 32-bit Xorshift PRNG & Monte Carlo Sampling Helpers
 * ------------------------------------------------------------------------- */
static uint16_t rng_lo = 0xACE1u;
static uint16_t rng_hi = 0x5B3Du;

static void rng_seed(uint16_t s0, uint16_t s1) {
    rng_lo = s0 ? s0 : 0xACE1u;
    rng_hi = s1 ? s1 : 0x5B3Du;
}

static uint16_t rng_u16(void) {
    uint16_t lo = rng_lo;
    uint16_t hi = rng_hi;
    hi ^= (uint16_t)((hi << 13) | (lo >> 3));
    lo ^= (uint16_t)(lo << 13);
    lo ^= (uint16_t)(hi >> 1);
    hi ^= (uint16_t)((hi << 5) | (lo >> 11));
    lo ^= (uint16_t)(lo << 5);
    rng_lo = lo;
    rng_hi = hi;
    return (uint16_t)(lo ^ hi);
}

static inline uint16_t rand_q12(void) {
    return rng_u16() >> 4;
}

static inline int16_t rand_signed_q12(void) {
    return (int16_t)((int16_t)(rng_u16() >> 3) - 4096);
}

/* Uniform random point inside unit sphere (Q4.12) */
static void rand_in_unit_sphere(vec3_t *out) {
    uint16_t tries;
    for (tries = 0u; tries < 16u; tries++) {
        int16_t rx = rand_signed_q12();
        int16_t ry = rand_signed_q12();
        int16_t rz = rand_signed_q12();
        uint16_t ax = (rx < 0) ? (uint16_t)(0u - (uint16_t)rx) : (uint16_t)rx;
        uint16_t ay = (ry < 0) ? (uint16_t)(0u - (uint16_t)ry) : (uint16_t)ry;
        uint16_t az = (rz < 0) ? (uint16_t)(0u - (uint16_t)rz) : (uint16_t)rz;
        uint16_t hi, lo, thi, tlo;
        UMUL16(ax, ax, hi, lo);
        UMUL16(ay, ay, thi, tlo);
        ADD32(hi, lo, thi, tlo);
        UMUL16(az, az, thi, tlo);
        ADD32(hi, lo, thi, tlo);
        /* Accept if 0.0156 < |v|^2 <= 1.0 (hi < 256 and not near 0) */
        if (hi < 256u && (hi > 3u || lo > 0u)) {
            out->x = rx;
            out->y = ry;
            out->z = rz;
            return;
        }
    }
    out->x = 0;
    out->y = 2048;
    out->z = 0;
}

/* Cosine-weighted hemisphere bounce around normal n: normalize(n + rand_unit) */
static void sample_cosine_hemisphere(const vec3_t *n, vec3_t *out) {
    vec3_t u;
    rand_in_unit_sphere(&u);
    vec3_normalize(&u);
    out->x = (int16_t)(n->x + u.x);
    out->y = (int16_t)(n->y + u.y);
    out->z = (int16_t)(n->z + u.z);
    /* Guard degenerate antipodal vector */
    int16_t sx = out->x < 0 ? (int16_t)(-out->x) : out->x;
    int16_t sy = out->y < 0 ? (int16_t)(-out->y) : out->y;
    int16_t sz = out->z < 0 ? (int16_t)(-out->z) : out->z;
    if ((uint16_t)(sx + sy + sz) < 256u) {
        *out = *n;
    } else {
        vec3_normalize(out);
    }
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
        uint16_t r = (uint16_t)spheres[i].radius;
        uint16_t hi, lo;
        spheres[i].inv_radius = fp_div(FP_ONE, spheres[i].radius);
        UMUL16(r, r, hi, lo);
        spheres[i].r2_hi = hi;
        spheres[i].r2_lo = lo;
    }
}

/* -------------------------------------------------------------------------
 * Ray-Scene Intersection & Shadow Transmittance
 * ------------------------------------------------------------------------- */
typedef struct {
    int16_t t;
    vec3_t pos;
    vec3_t normal;
    uint8_t mat_type;
    uint16_t albedo;
    int16_t roughness;
} hit_t;

static bool intersect_aabb(const vec3_t *ro, const vec3_t *rd,
                           int16_t max_t, int16_t *out_t, vec3_t *out_n) {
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
        t0 = fp_div((int16_t)(pedestal.min_x - rox), rdx);
        t1 = fp_div((int16_t)(pedestal.max_x - rox), rdx);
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
        t0 = fp_div((int16_t)(pedestal.min_y - roy), rdy);
        t1 = fp_div((int16_t)(pedestal.max_y - roy), rdy);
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
        t0 = fp_div((int16_t)(pedestal.min_z - roz), rdz);
        t1 = fp_div((int16_t)(pedestal.max_z - roz), rdz);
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
    return true;
}

/* Exact sphere intersection test returning hit distance t (or 0 if miss) */
static int16_t intersect_sphere(const sphere_t *sp, const vec3_t *ro,
                                const vec3_t *rd, int16_t max_t) {
    vec3_t oc;
    oc.x = (int16_t)(ro->x - sp->cx);
    oc.y = (int16_t)(ro->y - sp->cy);
    oc.z = (int16_t)(ro->z - sp->cz);

    int16_t b = vec3_dot(&oc, rd);
    if (sp->mat_type != MAT_GLASS && b >= 0) {
        return 0;
    }
    if ((int16_t)((int16_t)(-b) - sp->radius) >= max_t) {
        return 0;
    }

    /* oc^2 in Q8.24 (unsigned sum of squares) */
    uint16_t ax = (oc.x < 0) ? (uint16_t)(0u - (uint16_t)oc.x) : (uint16_t)oc.x;
    uint16_t ay = (oc.y < 0) ? (uint16_t)(0u - (uint16_t)oc.y) : (uint16_t)oc.y;
    uint16_t az = (oc.z < 0) ? (uint16_t)(0u - (uint16_t)oc.z) : (uint16_t)oc.z;
    uint16_t oc_hi, oc_lo, thi, tlo;
    UMUL16(ax, ax, oc_hi, oc_lo);
    UMUL16(ay, ay, thi, tlo);
    ADD32(oc_hi, oc_lo, thi, tlo);
    UMUL16(az, az, thi, tlo);
    ADD32(oc_hi, oc_lo, thi, tlo);

    /* c = oc^2 - r^2, disc = b^2 - c = b^2 + r^2 - oc^2 */
    uint16_t ab = (b < 0) ? (uint16_t)(0u - (uint16_t)b) : (uint16_t)b;
    uint16_t d_hi, d_lo;
    UMUL16(ab, ab, d_hi, d_lo);
    ADD32(d_hi, d_lo, sp->r2_hi, sp->r2_lo);
    SUB32(d_hi, d_lo, oc_hi, oc_lo);

    if ((int16_t)d_hi < 0) {
        return 0;
    }

    int16_t s = (int16_t)isqrt32(d_hi, d_lo);
    int16_t t = (int16_t)(-b - s);
    if (t <= FP_TMIN) {
        t = (int16_t)(-b + s);
    }
    if (t > FP_TMIN && t < max_t) {
        return t;
    }
    return 0;
}

static bool trace_scene(const vec3_t *ro, const vec3_t *rd, hit_t *hit) {
    int16_t best_t = FP_INF;
    int8_t hit_kind = -1; /* 0..3 = sphere, 10 = pedestal, 20..25 = room, 30 = light */
    vec3_t box_n;
    uint16_t i;

    /* 1. Test spheres */
    for (i = 0u; i < NUM_SPHERES; i++) {
        int16_t t = intersect_sphere(&spheres[i], ro, rd, best_t);
        if (t > 0) {
            best_t = t;
            hit_kind = (int8_t)i;
        }
    }

    /* 2. Test matte pedestal AABB */
    {
        int16_t bt;
        if (intersect_aabb(ro, rd, best_t, &bt, &box_n)) {
            best_t = bt;
            hit_kind = 10;
        }
    }

    /* 3. Test the 3 forward room planes + ceiling area light */
    if (rd->x < -8) {
        int16_t t = fp_div((int16_t)(ROOM_MIN_X - ro->x), rd->x);
        if (t > FP_TMIN && t < best_t) { best_t = t; hit_kind = 20; }
    } else if (rd->x > 8) {
        int16_t t = fp_div((int16_t)(ROOM_MAX_X - ro->x), rd->x);
        if (t > FP_TMIN && t < best_t) { best_t = t; hit_kind = 21; }
    }

    if (rd->y < -8) {
        int16_t t = fp_div((int16_t)(ROOM_MIN_Y - ro->y), rd->y);
        if (t > FP_TMIN && t < best_t) { best_t = t; hit_kind = 22; }
    } else if (rd->y > 8) {
        int16_t tl = fp_div((int16_t)(LIGHT_Y - ro->y), rd->y);
        if (tl > FP_TMIN && tl < best_t) {
            int16_t hx = (int16_t)(ro->x + fp_mul(tl, rd->x));
            int16_t hz = (int16_t)(ro->z + fp_mul(tl, rd->z));
            if (hx >= -LIGHT_HALF_X && hx <= LIGHT_HALF_X &&
                hz >= -LIGHT_HALF_Z && hz <= LIGHT_HALF_Z) {
                best_t = tl;
                hit_kind = 30;
            }
        }
        int16_t tc = fp_div((int16_t)(ROOM_MAX_Y - ro->y), rd->y);
        if (tc > FP_TMIN && tc < best_t) { best_t = tc; hit_kind = 23; }
    }

    if (rd->z < -8) {
        int16_t t = fp_div((int16_t)(ROOM_MIN_Z - ro->z), rd->z);
        if (t > FP_TMIN && t < best_t) { best_t = t; hit_kind = 24; }
    } else if (rd->z > 8) {
        int16_t t = fp_div((int16_t)(ROOM_MAX_Z - ro->z), rd->z);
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
        hit->albedo = sp->albedo;
        hit->roughness = sp->roughness;
    } else if (hit_kind == 10) {
        hit->normal = box_n;
        hit->mat_type = MAT_DIFFUSE;
        hit->albedo = pedestal.albedo;
    } else if (hit_kind == 30) {
        hit->normal.x = 0;
        hit->normal.y = -FP_ONE;
        hit->normal.z = 0;
        hit->mat_type = MAT_LIGHT;
        hit->albedo = FP_ONE;
    } else {
        hit->mat_type = MAT_DIFFUSE;
        hit->normal.x = 0;
        hit->normal.y = 0;
        hit->normal.z = 0;
        switch (hit_kind) {
            case 20: hit->normal.x =  FP_ONE; hit->albedo = ALB_LEFT_WALL;  break;
            case 21: hit->normal.x = -FP_ONE; hit->albedo = ALB_RIGHT_WALL; break;
            case 22: hit->normal.y =  FP_ONE; hit->albedo = ALB_FLOOR;      break;
            case 23: hit->normal.y = -FP_ONE; hit->albedo = ALB_CEILING;    break;
            case 24: hit->normal.z =  FP_ONE; hit->albedo = ALB_BACK_WALL;  break;
            default: hit->normal.z = -FP_ONE; hit->albedo = ALB_FRONT_WALL; break;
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

    if (intersect_aabb(ro, rd, max_t, &bt, &bn)) {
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
        if (!trace_scene(&ro, &rd, &hit)) {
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
            if (vec3_dot(&rd, &n) > 0) {
                n.x = (int16_t)(-n.x);
                n.y = (int16_t)(-n.y);
                n.z = (int16_t)(-n.z);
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

            if (to_l.y > 16) {
                uint16_t ax = (to_l.x < 0) ? (uint16_t)(0u - (uint16_t)to_l.x) : (uint16_t)to_l.x;
                uint16_t ay = (uint16_t)to_l.y;
                uint16_t az = (to_l.z < 0) ? (uint16_t)(0u - (uint16_t)to_l.z) : (uint16_t)to_l.z;
                uint16_t d2_hi, d2_lo, thi, tlo;
                UMUL16(ax, ax, d2_hi, d2_lo);
                UMUL16(ay, ay, thi, tlo);
                ADD32(d2_hi, d2_lo, thi, tlo);
                UMUL16(az, az, thi, tlo);
                ADD32(d2_hi, d2_lo, thi, tlo);

                uint16_t dist = isqrt32(d2_hi, d2_lo);
                if (dist > 32u) {
                    /* Normalize to_l using already-computed dist! */
                    vec3_t wi;
                    if (dist > 256u) {
                        uint16_t inv = udiv32_16(0x0100u, 0x0000u, dist);
                        uint16_t mh, ml, rlo, rhi;
                        int16_t c;

                        UMUL16(ax, inv, mh, ml);
                        rlo = (uint16_t)(ml + 2048u);
                        rhi = (uint16_t)(mh + (rlo < ml ? 1u : 0u));
                        c = (int16_t)((rhi << 4) | (rlo >> 12));
                        wi.x = (to_l.x < 0) ? (int16_t)(-c) : c;

                        UMUL16(ay, inv, mh, ml);
                        rlo = (uint16_t)(ml + 2048u);
                        rhi = (uint16_t)(mh + (rlo < ml ? 1u : 0u));
                        wi.y = (int16_t)((rhi << 4) | (rlo >> 12));

                        UMUL16(az, inv, mh, ml);
                        rlo = (uint16_t)(ml + 2048u);
                        rhi = (uint16_t)(mh + (rlo < ml ? 1u : 0u));
                        c = (int16_t)((rhi << 4) | (rlo >> 12));
                        wi.z = (to_l.z < 0) ? (int16_t)(-c) : c;
                    } else {
                        wi = to_l;
                        vec3_normalize(&wi);
                    }

                    int16_t cos_s = vec3_dot(&n, &wi);
                    int16_t cos_l = wi.y; /* dot((0,-1,0), -wi) = wi.y */
                    if (cos_s > 0 && cos_l > 0) {
                        int16_t shadow_t = (int16_t)(dist - 24u);
                        uint16_t vis = trace_shadow(&p_off, &wi, shadow_t);
                        if (vis > 0u) {
                            uint16_t d2_q10 = (uint16_t)((d2_hi << 2) | (d2_lo >> 14));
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
            if (throughput < 32u) {
                break;
            }
            ro = p_off;
            sample_cosine_hemisphere(&n, &rd);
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
            if (throughput < 32u) {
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
            if (throughput < 32u) {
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

static bool render_frame(render_cfg_t *cfg) {
    camera_t cam;
    uint16_t x, y;
    uint8_t s;

    build_camera(cfg->view_idx, &cam);

    c16_cls();
    c16_bgc(0);
    c16_flip(0, 0);
    c16_spr(160, 1);

    for (x = 0u; x < 320u; x++) {
        fs_err_cur[x] = 0;
        fs_err_nxt[x] = 0;
    }

    vec3_t fwd_f;
    fwd_f.x = fp_mul(cam.forward.x, CAM_FOCAL);
    fwd_f.y = fp_mul(cam.forward.y, CAM_FOCAL);
    fwd_f.z = fp_mul(cam.forward.z, CAM_FOCAL);

    uint8_t gx = 1u, gy = 1u;
    if (cfg->spp == 4u)       { gx = 2u; gy = 2u; }
    else if (cfg->spp == 8u)  { gx = 2u; gy = 4u; }
    else if (cfg->spp == 16u) { gx = 4u; gy = 4u; }
    else if (cfg->spp == 2u)  { gx = 2u; gy = 1u; }
    uint16_t step_x = (uint16_t)(CAM_PIX_STEP / gx);
    uint16_t step_y = (uint16_t)(CAM_PIX_STEP / gy);
    uint8_t gx_mask = (uint8_t)(gx - 1u);
    uint8_t gx_shift = (gx == 4u) ? 2u : (gx == 2u ? 1u : 0u);

    rng_seed(0x9E37u, (uint16_t)(0x79B9u ^ (uint16_t)cfg->spp ^ ((uint16_t)cfg->max_bounces << 8)));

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

            uint16_t avg_rad = udiv32_16(sum_hi, sum_lo, (uint16_t)cfg->spp);
            uint16_t srgb = tonemap_srgb(avg_rad);
            uint8_t shade = quantize_pixel(srgb, x, y, cfg->dither_mode);

            uint16_t byte_idx = x >> 1;
            if ((x & 1u) == 0u) {
                scanline_buf[byte_idx] = (uint8_t)(shade << 4);
            } else {
                scanline_buf[byte_idx] |= shade;
            }
        }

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
