/*
 * HYPER-VORTEX — Full-Screen 320x240 @ 60 FPS Chip16 Demoscene Production
 * Written in C99 and compiled with cc16 (-O2).
 *
 * Techniques used to push the 1 MHz Chip16 VM:
 *   1. Dual-layer 4-way hardware-FLIPped 192x144 procedural quadrant buffers
 *      (allocated on the heap via malloc so the .c16 ROM stays compact):
 *        - Layer A: 3D hyperbolic perspective fluted wormhole tunnel
 *        - Layer B: Color-0 transparent interference grid creating real-time
 *                   animated moire plasma across all 320x240 pixels in 8 cycles
 *   2. Real-time 24-bit smooth cosine palette cycling (11 curated jewel-tone
 *      cycling slots + dark drop-shadow slot + 3 luminous foreground accents
 *      + beat-synced strobe pulse)
 *   3. Real-time 3D perspective morphing geometry (48 vertices smoothly
 *      morphing between Cube, Torus, DNA Double Helix, and 3D Trefoil Knot)
 *      using division-free reciprocal LUT projection and 3-bucket Z-layering
 *   4. 3D warp starfield streaming out of the tunnel vanishing point
 *   5. Classic Amiga/C64 sine-wave bitmap scroller with 2-tone shaded glyphs
 *      and crisp 1-pixel drop shadow
 *   6. 4-channel Chip16 ADSR synthwave chiptune tracker (bass, lead, arp, drums)
 *
 * Interactive controls (optional — runs autonomously out of the box):
 *   Left / Right / A : Cycle 5 palette themes
 *   Up / Down        : Jump to next / previous 3D morph shape
 *   B                : Toggle moire interference layer
 *   Start            : Toggle audio mute
 */

#include <chip16.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

/* -------------------------------------------------------------------------
 * Fixed-point LUTs (100% 16-bit integer math, zero runtime divisions in loops)
 * ------------------------------------------------------------------------- */

/* 64-entry sine table, amplitude [-127..127] (1.7 fixed point). */
static const int8_t sin64[64] = {
       0,   12,   25,   37,   49,   60,   71,   81,
      90,   98,  106,  112,  117,  122,  125,  126,
     127,  126,  125,  122,  117,  112,  106,   98,
      90,   81,   71,   60,   49,   37,   25,   12,
       0,  -12,  -25,  -37,  -49,  -60,  -71,  -81,
     -90,  -98, -106, -112, -117, -122, -125, -126,
    -127, -126, -125, -122, -117, -112, -106,  -98,
     -90,  -81,  -71,  -60,  -49,  -37,  -25,  -12,
};

static inline int16_t fsin(uint16_t a) {
    return (int16_t)sin64[(a >> 2) & 63u];
}

static inline int16_t fcos(uint16_t a) {
    return (int16_t)sin64[((a >> 2) + 16u) & 63u];
}

/* Perspective reciprocal LUT: inv_z[i] = 16384 / (i*4 + 64) for i in 0..95. */
static uint16_t inv_z[96];

/* Fast 16-bit integer square root (used only to build 256-entry boot LUT) */
static uint16_t isqrt16(uint16_t n) {
    uint16_t res = 0;
    uint16_t bit = 1u << 14;
    while (bit > n) {
        bit >>= 2;
    }
    while (bit != 0) {
        if (n >= res + bit) {
            n -= res + bit;
            res = (res >> 1) + bit;
        } else {
            res >>= 1;
        }
        bit >>= 2;
    }
    return res;
}

/* Fast first-quadrant angle in [0..31] using 1-cycle signed hardware DIV! */
static inline uint8_t atan_quad(int16_t dx, int16_t dy) {
    if (dx >= dy) {
        int16_t idx = (int16_t)((dy << 4) / (dx + 1));
        if (idx > 16) idx = 16;
        return (uint8_t)idx;
    } else {
        int16_t idx = (int16_t)((dx << 4) / (dy + 1));
        if (idx > 16) idx = 16;
        return (uint8_t)(32 - idx);
    }
}

/* -------------------------------------------------------------------------
 * Dual 192x144 Procedural Quadrant Buffers (13,824 bytes each, on heap)
 * ------------------------------------------------------------------------- */

#define QUAD_W_BYTES 96u
#define QUAD_H       144u
#define QUAD_BYTES   (QUAD_W_BYTES * QUAD_H)

static uint16_t *quad_tunnel;
static uint16_t *quad_moire;

/* Bake both full-screen 320x240 procedural layers at 2x2 crisp retro cells
 * using 16-bit word writes + fast sqrt LUT + 1-cycle signed hardware DIV/REM
 * (boots in ~0.3s at 1 MHz!).
 *
 * Palette slots:
 *   0      : transparent / deep void
 *   1      : deep dark drop-shadow (for 3D orbs and scroller text)
 *   2..12  : 11 smooth cycling tunnel & moire plasma colors
 *   13..15 : luminous high-contrast foreground accents (3D object, stars, text)
 */
static void bake_layers(void) {
    uint8_t depth_lut[248];
    uint8_t sqrt_hi[240];
    uint8_t sqrt_lo[256];
    uint16_t i;

    for (i = 0; i < 248u; i++) {
        depth_lut[i] = (uint8_t)((int16_t)920 / (int16_t)(i + 14u));
    }
    for (i = 0; i < 240u; i++) {
        sqrt_hi[i] = (uint8_t)isqrt16((uint16_t)((i << 8) + 128u));
    }
    for (i = 0; i < 256u; i++) {
        sqrt_lo[i] = (uint8_t)isqrt16(i);
    }

    uint16_t cy;
    for (cy = 0; cy < 72u; cy++) {
        int16_t dy = (int16_t)((71u - cy) * 2u + 1u);
        uint16_t dy2 = (uint16_t)(dy * dy);
        uint16_t row0 = (uint16_t)(cy * 96u);
        uint16_t row1 = (uint16_t)(row0 + 48u);

        uint16_t cxw;
        for (cxw = 0; cxw < 48u; cxw++) {
            int16_t dx0 = (int16_t)((95u - (cxw * 2u)) * 2u + 1u);
            int16_t dx1 = (int16_t)(dx0 - 2);

            uint16_t d0 = (uint16_t)((uint16_t)(dx0 * dx0) + dy2);
            uint16_t d1 = (uint16_t)((uint16_t)(dx1 * dx1) + dy2);
            uint16_t r0 = (d0 < 256u) ? (uint16_t)sqrt_lo[d0] : (uint16_t)sqrt_hi[d0 >> 8];
            uint16_t r1 = (d1 < 256u) ? (uint16_t)sqrt_lo[d1] : (uint16_t)sqrt_hi[d1 >> 8];
            if (r0 > 246u) r0 = 246u;
            if (r1 > 246u) r1 = 246u;

            uint8_t a0 = atan_quad(dx0, dy);
            uint8_t a1 = atan_quad(dx1, dy);

            /* 8-petal seamless radial flute warp (symmetric at a=0 and a=32) */
            int16_t fl0 = (int16_t)sin64[(uint16_t)(a0 * 2u + 16u) & 63u] >> 5;
            int16_t fl1 = (int16_t)sin64[(uint16_t)(a1 * 2u + 16u) & 63u] >> 5;

            /* Layer A: Hyperbolic wormhole tunnel mapped to cycling colors 2..12 */
            int16_t t0 = (int16_t)depth_lut[r0] + fl0;
            int16_t t1 = (int16_t)depth_lut[r1] + fl1;
            if (t0 < 0) t0 += 11;
            if (t1 < 0) t1 += 11;
            uint8_t c0 = (uint8_t)(2 + (t0 % 11));
            uint8_t c1 = (uint8_t)(2 + (t1 % 11));

            uint8_t b0 = (uint8_t)((c0 << 4) | c0);
            uint8_t b1 = (uint8_t)((c1 << 4) | c1);
            uint16_t w_tun = (uint16_t)(((uint16_t)b1 << 8) | (uint16_t)b0);
            quad_tunnel[row0 + cxw] = w_tun;
            quad_tunnel[row1 + cxw] = w_tun;

            /* Layer B: Transparent moire interference rings (~28% coverage,
             * color 0 transparent so Layer A shines through!) */
            uint8_t m0 = 0u;
            uint8_t m1 = 0u;
            if ((((r0 >> 3) + (a0 >> 2)) & 3u) == 0u && r0 > 20u) {
                uint8_t mc0 = (uint8_t)(2 + (((int16_t)depth_lut[r0] + 5) % 11));
                m0 = (uint8_t)((mc0 << 4) | mc0);
            }
            if ((((r1 >> 3) + (a1 >> 2)) & 3u) == 0u && r1 > 20u) {
                uint8_t mc1 = (uint8_t)(2 + (((int16_t)depth_lut[r1] + 5) % 11));
                m1 = (uint8_t)((mc1 << 4) | mc1);
            }
            uint16_t w_moi = (uint16_t)(((uint16_t)m1 << 8) | (uint16_t)m0);
            quad_moire[row0 + cxw] = w_moi;
            quad_moire[row1 + cxw] = w_moi;
        }
    }
}

/* -------------------------------------------------------------------------
 * Dynamic 24-bit Jewel-Tone Cosine Palette Synthesizer (5 Themes + Beat Pulse)
 * NOTE: Chip16 / mash16 PAL memory format is 16 entries x 3 bytes in B, G, R!
 * ------------------------------------------------------------------------- */

static uint8_t pal_buf[48];

static inline uint8_t clamp_u8(int16_t v) {
    if (v < 0) return 0;
    if (v > 255) return 255;
    return (uint8_t)v;
}

static inline void set_pal_rgb(uint8_t idx, int16_t r, int16_t g, int16_t b) {
    uint16_t off = (uint16_t)idx * 3u;
    pal_buf[off + 0u] = clamp_u8(b);
    pal_buf[off + 1u] = clamp_u8(g);
    pal_buf[off + 2u] = clamp_u8(r);
}

typedef struct {
    uint8_t r_phase, g_phase, b_phase;
    int16_t r_base, g_base, b_base;
    int16_t r_amp,  g_amp,  b_amp;
    uint8_t acc1_r, acc1_g, acc1_b;
    uint8_t acc2_r, acc2_g, acc2_b;
} PalTheme;

/* Curated jewel-tone harmonic sine palettes (zero muddy browns!) */
static const PalTheme themes[5] = {
    /* 0: Synthwave Outrun (deep indigo -> electric violet -> neon magenta) */
    {   0,  16, 128,   92,  14, 118,   88,  18,  84,    30, 235, 255,   175, 252, 255 },
    /* 1: Solar Magma (obsidian -> crimson -> molten orange -> solar gold) */
    {   0,  32,  64,  118,  34,  14,  104,  48,  16,    70, 220, 255,   195, 248, 255 },
    /* 2: Cyber Emerald (abyssal teal -> matrix green -> bioluminescent aqua) */
    {  64,   0,  32,   12,  96,  72,   14,  88,  68,   255,  70, 225,   255, 190, 250 },
    /* 3: Aurora Borealis (midnight blue -> royal cobalt -> sky cyan -> mint) */
    { 192,  48,   0,   24,  78, 128,   24,  74,  92,   255, 210,  60,   255, 245, 175 },
    /* 4: Amiga Copper (deep violet -> ruby -> coral -> royal blue) */
    {   0,  96, 160,  104,  30, 108,   96,  34,  92,   255, 245,  80,   255, 255, 200 },
};

static void update_palette(uint16_t frame, uint8_t theme_id, uint8_t beat_flash) {
    const PalTheme *th = &themes[theme_id];
    int16_t pulse = (int16_t)beat_flash * 6;

    /* Slot 0: deep void; Slot 1: crisp dark outline/drop-shadow */
    set_pal_rgb(0, 5, 3, 12);
    set_pal_rgb(1, 8, 5, 18);

    /* Slots 2..12: 11 smooth cycling tunnel & moire plasma colors (11 * 23 = 253 ~ 256!) */
    uint16_t base_phase = (uint16_t)(frame * 3u);
    uint8_t i;
    for (i = 0; i < 11u; i++) {
        uint16_t ph = (uint16_t)((uint16_t)i * 23u + base_phase);
        int16_t sr = fsin(ph + th->r_phase);
        int16_t sg = fsin(ph + th->g_phase);
        int16_t sb = fsin(ph + th->b_phase);

        int16_t r = th->r_base + ((sr * th->r_amp) >> 7) + pulse;
        int16_t g = th->g_base + ((sg * th->g_amp) >> 7) + pulse;
        int16_t b = th->b_base + ((sb * th->b_amp) >> 7) + pulse;

        set_pal_rgb((uint8_t)(2u + i), r, g, b);
    }

    /* Slots 13..15: luminous high-contrast foreground accents */
    set_pal_rgb(13, (int16_t)th->acc1_r, (int16_t)th->acc1_g, (int16_t)th->acc1_b);
    set_pal_rgb(14, (int16_t)th->acc2_r, (int16_t)th->acc2_g, (int16_t)th->acc2_b);
    set_pal_rgb(15, 255, 255, 255);

    c16_pal(pal_buf);
}

/* -------------------------------------------------------------------------
 * Real-Time 3D Morphing Geometry (48 Vertices, 4 Morph Targets)
 * ------------------------------------------------------------------------- */

#define NUM_VERTS 48u

typedef struct {
    int8_t x;
    int8_t y;
    int8_t z;
} Vec3;

static Vec3 shapes[4][NUM_VERTS];

static void init_3d_shapes(void) {
    uint16_t i;

    /* Shape 0: 3D Holographic Cube (8 corners + 3 beads on each of 12 edges + 4 core) */
    static const int8_t cube_c[8][3] = {
        {-54, -54, -54}, { 54, -54, -54}, { 54,  54, -54}, {-54,  54, -54},
        {-54, -54,  54}, { 54, -54,  54}, { 54,  54,  54}, {-54,  54,  54},
    };
    static const uint8_t cube_e[12][2] = {
        {0,1},{1,2},{2,3},{3,0},
        {4,5},{5,6},{6,7},{7,4},
        {0,4},{1,5},{2,6},{3,7},
    };
    uint16_t idx = 0;
    for (i = 0; i < 8u; i++) {
        shapes[0][idx].x = cube_c[i][0];
        shapes[0][idx].y = cube_c[i][1];
        shapes[0][idx].z = cube_c[i][2];
        idx++;
    }
    for (i = 0; i < 12u; i++) {
        int16_t x0 = cube_c[cube_e[i][0]][0], y0 = cube_c[cube_e[i][0]][1], z0 = cube_c[cube_e[i][0]][2];
        int16_t x1 = cube_c[cube_e[i][1]][0], y1 = cube_c[cube_e[i][1]][1], z1 = cube_c[cube_e[i][1]][2];
        uint16_t k;
        for (k = 1; k <= 3u; k++) {
            shapes[0][idx].x = (int8_t)(x0 + (((x1 - x0) * (int16_t)k) >> 2));
            shapes[0][idx].y = (int8_t)(y0 + (((y1 - y0) * (int16_t)k) >> 2));
            shapes[0][idx].z = (int8_t)(z0 + (((z1 - z0) * (int16_t)k) >> 2));
            idx++;
        }
    }
    shapes[0][44].x =   0; shapes[0][44].y =   0; shapes[0][44].z =   0;
    shapes[0][45].x =  22; shapes[0][45].y =   0; shapes[0][45].z =   0;
    shapes[0][46].x =   0; shapes[0][46].y =  22; shapes[0][46].z =   0;
    shapes[0][47].x =   0; shapes[0][47].y =   0; shapes[0][47].z =  22;

    /* Shape 1: 3D Parametric Torus (8 major rings x 6 minor tube points) */
    idx = 0;
    uint16_t u, v;
    for (u = 0; u < 8u; u++) {
        uint16_t au = (uint16_t)(u * 32u);
        int16_t cu = fcos(au);
        int16_t su = fsin(au);
        for (v = 0; v < 6u; v++) {
            uint16_t av = (uint16_t)(v * 42u);
            int16_t rad = 54 + ((fcos(av) * 24) >> 7);
            shapes[1][idx].x = (int8_t)((rad * cu) >> 7);
            shapes[1][idx].y = (int8_t)((rad * su) >> 7);
            shapes[1][idx].z = (int8_t)((fsin(av) * 26) >> 7);
            idx++;
        }
    }

    /* Shape 2: 3D DNA Double Helix (2 strands x 18 + 12 rungs) */
    idx = 0;
    for (i = 0; i < 18u; i++) {
        int16_t y = (int16_t)(-68 + (int16_t)i * 8);
        uint16_t a = (uint16_t)(i * 22u);
        int16_t hx = (int16_t)((fcos(a) * 42) >> 7);
        int16_t hz = (int16_t)((fsin(a) * 42) >> 7);
        shapes[2][idx].x = (int8_t)hx;  shapes[2][idx].y = (int8_t)y; shapes[2][idx].z = (int8_t)hz;  idx++;
        shapes[2][idx].x = (int8_t)-hx; shapes[2][idx].y = (int8_t)y; shapes[2][idx].z = (int8_t)-hz; idx++;
    }
    for (i = 0; i < 6u; i++) {
        int16_t y = (int16_t)(-60 + (int16_t)i * 24);
        uint16_t a = (uint16_t)(i * 66u);
        int16_t hx = (int16_t)((fcos(a) * 18) >> 7);
        int16_t hz = (int16_t)((fsin(a) * 18) >> 7);
        shapes[2][idx].x = (int8_t)hx;  shapes[2][idx].y = (int8_t)y; shapes[2][idx].z = (int8_t)hz;  idx++;
        shapes[2][idx].x = (int8_t)-hx; shapes[2][idx].y = (int8_t)y; shapes[2][idx].z = (int8_t)-hz; idx++;
    }

    /* Shape 3: 3D Trefoil Knot */
    for (i = 0; i < NUM_VERTS; i++) {
        uint16_t t = (uint16_t)((i * 256u) / NUM_VERTS);
        int16_t x = ((fsin(t) * 28) >> 7) + ((fsin((uint16_t)(t * 2u)) * 44) >> 7);
        int16_t y = ((fcos(t) * 28) >> 7) - ((fcos((uint16_t)(t * 2u)) * 44) >> 7);
        int16_t z = (fsin((uint16_t)(t * 3u)) * 46) >> 7;
        shapes[3][i].x = (int8_t)x;
        shapes[3][i].y = (int8_t)y;
        shapes[3][i].z = (int8_t)z;
    }
}

/* Depth-scaled glowing orb sprites with dark 1px outline (color 1) for crisp pop */
static const uint8_t orb_far[8] = {
    0x01, 0x10,
    0x1d, 0xd1,
    0x1d, 0xd1,
    0x01, 0x10,
};

static const uint8_t orb_mid[18] = {
    0x00, 0x11, 0x00,
    0x01, 0xdd, 0x10,
    0x1d, 0xee, 0xd1,
    0x1d, 0xee, 0xd1,
    0x01, 0xdd, 0x10,
    0x00, 0x11, 0x00,
};

static const uint8_t orb_near[32] = {
    0x00, 0x11, 0x11, 0x00,
    0x01, 0xdd, 0xdd, 0x10,
    0x1d, 0xee, 0xee, 0xd1,
    0x1d, 0xef, 0xfe, 0xd1,
    0x1d, 0xef, 0xfe, 0xd1,
    0x1d, 0xee, 0xee, 0xd1,
    0x01, 0xdd, 0xdd, 0x10,
    0x00, 0x11, 0x11, 0x00,
};

typedef struct {
    int16_t sx;
    int16_t sy;
    int8_t  bucket;
} ProjVert;

static ProjVert proj_verts[NUM_VERTS];

static void render_3d_object(uint16_t frame, uint8_t shape_a, uint8_t shape_b, uint16_t morph_t) {
    uint16_t ax = (uint16_t)(frame * 2u);
    uint16_t ay = (uint16_t)(frame * 3u);
    uint16_t az = (uint16_t)(frame);

    int16_t sx_a = fsin(ax), cx_a = fcos(ax);
    int16_t sy_a = fsin(ay), cy_a = fcos(ay);
    int16_t sz_a = fsin(az), cz_a = fcos(az);

    int16_t m00 = (cy_a * cz_a) >> 7;
    int16_t m01 = (((sx_a * sy_a) >> 7) * cz_a - cx_a * sz_a) >> 7;
    int16_t m02 = (((cx_a * sy_a) >> 7) * cz_a + sx_a * sz_a) >> 7;

    int16_t m10 = (cy_a * sz_a) >> 7;
    int16_t m11 = (((sx_a * sy_a) >> 7) * sz_a + cx_a * cz_a) >> 7;
    int16_t m12 = (((cx_a * sy_a) >> 7) * sz_a - sx_a * cz_a) >> 7;

    int16_t m20 = -sy_a;
    int16_t m21 = (sx_a * cy_a) >> 7;
    int16_t m22 = (cx_a * cy_a) >> 7;

    /* Centered framing with gentle breathing zoom */
    int16_t cam_z_base = 200 + (fsin((uint16_t)(frame * 2u)) >> 3);

    uint16_t i;
    for (i = 0; i < NUM_VERTS; i++) {
        int16_t vx, vy, vz;
        if (morph_t == 0u || shape_a == shape_b) {
            vx = shapes[shape_a][i].x;
            vy = shapes[shape_a][i].y;
            vz = shapes[shape_a][i].z;
        } else {
            int16_t ax0 = shapes[shape_a][i].x;
            int16_t ay0 = shapes[shape_a][i].y;
            int16_t az0 = shapes[shape_a][i].z;
            vx = ax0 + (((int16_t)(shapes[shape_b][i].x - ax0) * (int16_t)morph_t) >> 6);
            vy = ay0 + (((int16_t)(shapes[shape_b][i].y - ay0) * (int16_t)morph_t) >> 6);
            vz = az0 + (((int16_t)(shapes[shape_b][i].z - az0) * (int16_t)morph_t) >> 6);
        }

        int16_t rx = (vx * m00 + vy * m01 + vz * m02) >> 7;
        int16_t ry = (vx * m10 + vy * m11 + vz * m12) >> 7;
        int16_t rz = (vx * m20 + vy * m21 + vz * m22) >> 7;

        int16_t zcam = rz + cam_z_base;
        int16_t zi = (zcam - 64) >> 2;
        if (zi < 0) zi = 0;
        if (zi > 95) zi = 95;
        int16_t persp = (int16_t)inv_z[zi];

        /* Scale >> 7 frames the 3D object crisply in a ~135px center halo */
        proj_verts[i].sx = 160 + ((rx * persp) >> 7);
        proj_verts[i].sy = 104 + ((ry * persp) >> 7);
        if (rz > 22) {
            proj_verts[i].bucket = 0;
        } else if (rz > -22) {
            proj_verts[i].bucket = 1;
        } else {
            proj_verts[i].bucket = 2;
        }
    }

    /* Painter's algorithm in 3 passes (far -> mid -> near) */
    c16_flip(0, 0);
    c16_spr(2, 4);
    for (i = 0; i < NUM_VERTS; i++) {
        if (proj_verts[i].bucket == 0) {
            c16_drw(proj_verts[i].sx - 2, proj_verts[i].sy - 2, orb_far);
        }
    }
    c16_spr(3, 6);
    for (i = 0; i < NUM_VERTS; i++) {
        if (proj_verts[i].bucket == 1) {
            c16_drw(proj_verts[i].sx - 3, proj_verts[i].sy - 3, orb_mid);
        }
    }
    c16_spr(4, 8);
    for (i = 0; i < NUM_VERTS; i++) {
        if (proj_verts[i].bucket == 2) {
            c16_drw(proj_verts[i].sx - 4, proj_verts[i].sy - 4, orb_near);
        }
    }
}

/* -------------------------------------------------------------------------
 * 3D Warp Starfield (16 Stars)
 * ------------------------------------------------------------------------- */

#define NUM_STARS 16u

typedef struct {
    int16_t x;
    int16_t y;
    int16_t z;
} Star;

static Star stars[NUM_STARS];

static const uint8_t star_far_spr[2]  = { 0xee, 0xee };
static const uint8_t star_near_spr[2] = { 0xff, 0xff };

static void respawn_star(Star *s, uint16_t z_init) {
    s->x = (int16_t)c16_rnd(127) - 64;
    s->y = (int16_t)c16_rnd(95) - 48;
    if (s->x > -8 && s->x < 8 && s->y > -8 && s->y < 8) {
        s->x += 24;
    }
    s->z = (int16_t)z_init;
}

static void init_stars(void) {
    uint16_t i;
    for (i = 0; i < NUM_STARS; i++) {
        respawn_star(&stars[i], (uint16_t)(80u + i * 20u));
    }
}

static void update_and_draw_stars(int16_t cx, int16_t cy) {
    c16_flip(0, 0);
    c16_spr(1, 2);
    uint16_t i;
    for (i = 0; i < NUM_STARS; i++) {
        stars[i].z -= 4;
        if (stars[i].z <= 68) {
            respawn_star(&stars[i], 400u);
        }
        int16_t zi = (stars[i].z - 64) >> 2;
        if (zi < 0) zi = 0;
        if (zi > 95) zi = 95;
        int16_t persp = (int16_t)inv_z[zi];
        int16_t sx = cx + ((stars[i].x * persp) >> 5);
        int16_t sy = cy + ((stars[i].y * persp) >> 5);
        if (sx < 0 || sx > 318 || sy < 0 || sy > 238) {
            respawn_star(&stars[i], 400u);
        } else {
            c16_drw(sx, sy, (stars[i].z < 200) ? star_near_spr : star_far_spr);
        }
    }
}

/* -------------------------------------------------------------------------
 * Sine-Wave Bitmap Scroller (5x7 Font baked to 6x8 2-tone + drop-shadow!)
 * ------------------------------------------------------------------------- */

static const char font_chars[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-/*+!.";

static const uint8_t font_bits[42][7] = {
    {0x0e,0x11,0x11,0x1f,0x11,0x11,0x11}, /* A */
    {0x1e,0x11,0x11,0x1e,0x11,0x11,0x1e}, /* B */
    {0x0e,0x11,0x10,0x10,0x10,0x11,0x0e}, /* C */
    {0x1c,0x12,0x11,0x11,0x11,0x12,0x1c}, /* D */
    {0x1f,0x10,0x10,0x1e,0x10,0x10,0x1f}, /* E */
    {0x1f,0x10,0x10,0x1e,0x10,0x10,0x10}, /* F */
    {0x0e,0x11,0x10,0x17,0x11,0x11,0x0f}, /* G */
    {0x11,0x11,0x11,0x1f,0x11,0x11,0x11}, /* H */
    {0x0e,0x04,0x04,0x04,0x04,0x04,0x0e}, /* I */
    {0x07,0x02,0x02,0x02,0x02,0x12,0x0c}, /* J */
    {0x11,0x12,0x14,0x18,0x14,0x12,0x11}, /* K */
    {0x10,0x10,0x10,0x10,0x10,0x10,0x1f}, /* L */
    {0x11,0x1b,0x15,0x15,0x11,0x11,0x11}, /* M */
    {0x11,0x19,0x15,0x13,0x11,0x11,0x11}, /* N */
    {0x0e,0x11,0x11,0x11,0x11,0x11,0x0e}, /* O */
    {0x1e,0x11,0x11,0x1e,0x10,0x10,0x10}, /* P */
    {0x0e,0x11,0x11,0x11,0x15,0x12,0x0d}, /* Q */
    {0x1e,0x11,0x11,0x1e,0x14,0x12,0x11}, /* R */
    {0x0f,0x10,0x10,0x0e,0x01,0x01,0x1e}, /* S */
    {0x1f,0x04,0x04,0x04,0x04,0x04,0x04}, /* T */
    {0x11,0x11,0x11,0x11,0x11,0x11,0x0e}, /* U */
    {0x11,0x11,0x11,0x11,0x11,0x0a,0x04}, /* V */
    {0x11,0x11,0x11,0x15,0x15,0x1b,0x11}, /* W */
    {0x11,0x11,0x0a,0x04,0x0a,0x11,0x11}, /* X */
    {0x11,0x11,0x0a,0x04,0x04,0x04,0x04}, /* Y */
    {0x1f,0x01,0x02,0x04,0x08,0x10,0x1f}, /* Z */
    {0x0e,0x11,0x13,0x15,0x19,0x11,0x0e}, /* 0 */
    {0x04,0x0c,0x04,0x04,0x04,0x04,0x0e}, /* 1 */
    {0x0e,0x11,0x01,0x02,0x04,0x08,0x1f}, /* 2 */
    {0x1e,0x01,0x01,0x0e,0x01,0x01,0x1e}, /* 3 */
    {0x02,0x06,0x0a,0x12,0x1f,0x02,0x02}, /* 4 */
    {0x1f,0x10,0x1e,0x01,0x01,0x11,0x0e}, /* 5 */
    {0x0e,0x10,0x1e,0x11,0x11,0x11,0x0e}, /* 6 */
    {0x1f,0x01,0x02,0x04,0x08,0x08,0x08}, /* 7 */
    {0x0e,0x11,0x11,0x0e,0x11,0x11,0x0e}, /* 8 */
    {0x0e,0x11,0x11,0x0f,0x01,0x01,0x0e}, /* 9 */
    {0x00,0x00,0x00,0x1f,0x00,0x00,0x00}, /* - */
    {0x01,0x02,0x02,0x04,0x08,0x08,0x10}, /* / */
    {0x00,0x15,0x0e,0x1f,0x0e,0x15,0x00}, /* * */
    {0x00,0x04,0x04,0x1f,0x04,0x04,0x00}, /* + */
    {0x04,0x04,0x04,0x04,0x04,0x00,0x04}, /* ! */
    {0x00,0x00,0x00,0x00,0x00,0x0c,0x0c}, /* . */
};

static uint8_t *glyph_sprites;
static uint8_t char_to_glyph[128];

static void bake_font(void) {
    uint16_t i;
    for (i = 0; i < 128u; i++) {
        char_to_glyph[i] = 255u;
    }
    for (i = 0; i < 42u; i++) {
        char_to_glyph[(uint8_t)font_chars[i]] = (uint8_t)i;
        uint8_t *dst = glyph_sprites + i * 24u;
        uint16_t row;
        for (row = 0; row < 8u; row++) {
            uint8_t bits = (row < 7u) ? font_bits[i][row] : 0u;
            uint8_t prev = (row > 0u) ? font_bits[i][row - 1u] : 0u;
            uint8_t col = (row < 3u) ? 0x0fu : ((row < 5u) ? 0x0eu : 0x0du);

            /* 6px wide glyph with crisp 1px down-right drop shadow (color 1) */
            uint8_t p[6];
            uint16_t c;
            for (c = 0; c < 6u; c++) {
                uint8_t fg = (c < 5u) ? ((bits >> (4u - c)) & 1u) : 0u;
                uint8_t sh = (c > 0u) ? ((prev >> (5u - c)) & 1u) : 0u;
                p[c] = fg ? col : (sh ? 1u : 0u);
            }
            dst[row * 3u + 0u] = (uint8_t)((p[0] << 4) | p[1]);
            dst[row * 3u + 1u] = (uint8_t)((p[2] << 4) | p[3]);
            dst[row * 3u + 2u] = (uint8_t)((p[4] << 4) | p[5]);
        }
    }
}

static const char scroll_msg[] =
    "    *** HYPER-VORTEX ***   COMPILED BY CC16 C99 COMPILER FOR CHIP16 1MHZ VM   //   "
    "320X240 @ 60FPS   //   DUAL-LAYER MOIRE TUNNEL + REALTIME 3D MORPHING + 4-CH SYNTH   //   "
    "DPAD/A-THEME  UP/DN-SHAPE  B-MOIRE  START-MUTE   //   GREETZ TO CHIP16 + MASH16!    ";

#define SCROLL_LEN 246u

static void draw_scroller(uint16_t frame) {
    uint16_t scroll_px = (uint16_t)(frame * 2u);
    uint16_t first_char = (uint16_t)((scroll_px >> 3) % SCROLL_LEN);
    int16_t sub_x = (int16_t)(scroll_px & 7u);

    c16_flip(0, 0);
    c16_spr(3, 8);

    uint16_t i;
    for (i = 0; i < 41u; i++) {
        uint16_t ci = first_char + i;
        if (ci >= SCROLL_LEN) ci -= SCROLL_LEN;
        uint8_t ch = (uint8_t)scroll_msg[ci];
        if (ch < 128u) {
            uint8_t gi = char_to_glyph[ch];
            if (gi != 255u) {
                int16_t x = (int16_t)(i * 8u) - sub_x;
                int16_t y = 214 + (fsin((uint16_t)(frame * 4u + i * 10u)) >> 4);
                c16_drw(x, y, glyph_sprites + (uint16_t)gi * 24u);
            }
        }
    }
}

/* -------------------------------------------------------------------------
 * 4-Channel Chip16 Synthwave Chiptune Tracker
 * ------------------------------------------------------------------------- */

static const uint16_t seq_bass[32] = {
    110, 220, 110, 220, 110, 220, 131, 220,
     87, 175,  87, 175,  87, 175, 110, 175,
     65, 131,  65, 131,  65, 131,  98, 131,
     98, 196,  98, 196,  98, 196, 123, 196,
};

static const uint16_t seq_lead[32] = {
    440,   0, 523,   0, 659,   0, 587, 523,
    440,   0,   0, 349, 440,   0, 523,   0,
    523,   0, 659,   0, 784,   0, 659, 523,
    587,   0, 659, 587, 494,   0, 392,   0,
};

static const uint16_t seq_arp[32] = {
    220, 262, 330, 440, 220, 262, 330, 440,
    175, 220, 262, 349, 175, 220, 262, 349,
    131, 165, 196, 262, 131, 165, 196, 262,
    196, 247, 294, 392, 196, 247, 294, 392,
};

static void init_synth(void) {
    c16_snc(0);
    c16_sng(C16_SNG_AD(0, 2), C16_SNG_VTSR(11, C16_WAVE_SAWTOOTH, 6, 1));
    c16_snc(1);
    c16_sng(C16_SNG_AD(0, 3), C16_SNG_VTSR(9, C16_WAVE_PULSE, 5, 2));
    c16_snc(2);
    c16_sng(C16_SNG_AD(0, 1), C16_SNG_VTSR(6, C16_WAVE_TRIANGLE, 3, 1));
    c16_snc(3);
    c16_sng(C16_SNG_AD(0, 1), C16_SNG_VTSR(8, C16_WAVE_NOISE, 0, 1));
}

static uint8_t step_music(uint8_t step, bool muted) {
    uint8_t flash = 0;
    if ((step & 3u) == 0u) {
        flash = 5u;
    } else if ((step & 3u) == 2u) {
        flash = 3u;
    }
    if (muted) {
        return flash;
    }
    uint16_t f;
    f = seq_bass[step];
    if (f != 0u) {
        c16_snc(0);
        c16_snp(f, 95);
    }
    f = seq_lead[step];
    if (f != 0u) {
        c16_snc(1);
        c16_snp(f, 135);
    }
    f = seq_arp[step];
    if (f != 0u) {
        c16_snc(2);
        c16_snp(f, 75);
    }
    c16_snc(3);
    if ((step & 3u) == 0u) {
        c16_snp(140, 45);
    } else if ((step & 3u) == 2u) {
        c16_snp(520, 55);
    } else {
        c16_snp(1800, 18);
    }
    return flash;
}

/* -------------------------------------------------------------------------
 * Main 60 FPS Demo Loop
 * ------------------------------------------------------------------------- */

int main(void) {
    quad_tunnel   = (uint16_t *)malloc(QUAD_BYTES);
    quad_moire    = (uint16_t *)malloc(QUAD_BYTES);
    glyph_sprites = (uint8_t *)malloc(42u * 24u);

    uint16_t i;
    for (i = 0; i < 96u; i++) {
        inv_z[i] = (uint16_t)((int16_t)16384 / (int16_t)(i * 4u + 64u));
    }

    bake_layers();
    init_3d_shapes();
    init_stars();
    bake_font();
    init_synth();

    uint16_t frame = 0;
    uint8_t theme_id = 0;
    uint8_t shape_a = 0;
    uint8_t shape_b = 0;
    uint16_t morph_t = 0;
    uint16_t shape_timer = 0;
    uint8_t beat_flash = 0;
    uint8_t music_step = 0;
    uint8_t music_tick = 0;
    bool show_moire = true;
    bool muted = false;
    uint16_t prev_pad = 0;

    for (;;) {
        c16_vblnk();

        uint16_t pad = c16_pad1();
        uint16_t pressed = pad & (uint16_t)(~prev_pad);
        prev_pad = pad;

        if (pressed & (C16_BTN_RIGHT | C16_BTN_A)) {
            theme_id = (uint8_t)((theme_id + 1u) % 5u);
        }
        if (pressed & C16_BTN_LEFT) {
            theme_id = (uint8_t)((theme_id + 4u) % 5u);
        }
        if (pressed & C16_BTN_UP) {
            shape_a = shape_b;
            shape_b = (uint8_t)((shape_a + 1u) & 3u);
            morph_t = 1u;
            shape_timer = 0u;
        }
        if (pressed & C16_BTN_DOWN) {
            shape_a = shape_b;
            shape_b = (uint8_t)((shape_a + 3u) & 3u);
            morph_t = 1u;
            shape_timer = 0u;
        }
        if (pressed & C16_BTN_B) {
            show_moire = !show_moire;
        }
        if (pressed & C16_BTN_START) {
            muted = !muted;
            if (muted) c16_snd0();
        }

        if (music_tick == 0u) {
            uint8_t bf = step_music(music_step, muted);
            if (bf > beat_flash) beat_flash = bf;
            music_step = (uint8_t)((music_step + 1u) & 31u);
            music_tick = 7u;
        }
        music_tick--;

        if (morph_t > 0u) {
            morph_t++;
            if (morph_t >= 64u) {
                shape_a = shape_b;
                morph_t = 0u;
            }
        } else {
            shape_timer++;
            if (shape_timer >= 180u) {
                shape_timer = 0u;
                shape_b = (uint8_t)((shape_a + 1u) & 3u);
                morph_t = 1u;
            }
        }
        if ((frame & 511u) == 511u) {
            theme_id = (uint8_t)((theme_id + 1u) % 5u);
        }

        update_palette(frame, theme_id, beat_flash);
        if (beat_flash > 0u) beat_flash--;

        int16_t cx1 = 160 + ((fsin((uint16_t)(frame * 2u)) * 28) >> 7);
        int16_t cy1 = 120 + ((fcos((uint16_t)(frame * 3u)) * 20) >> 7);

        int16_t cx2 = 160 - ((fcos((uint16_t)(frame * 3u)) * 28) >> 7);
        int16_t cy2 = 120 + ((fsin((uint16_t)(frame * 2u)) * 20) >> 7);

        /* ---- LAYER A: Full-screen 320x240 3D hyperbolic tunnel (4 cycles!) ---- */
        c16_spr(QUAD_W_BYTES, QUAD_H);
        c16_flip(0, 0);
        c16_drw(cx1 - 192, cy1 - 144, quad_tunnel);
        c16_flip(1, 0);
        c16_drw(cx1,       cy1 - 144, quad_tunnel);
        c16_flip(0, 1);
        c16_drw(cx1 - 192, cy1,       quad_tunnel);
        c16_flip(1, 1);
        c16_drw(cx1,       cy1,       quad_tunnel);

        /* ---- LAYER B: Counter-swaying transparent moire plasma (4 cycles!) ---- */
        if (show_moire) {
            c16_flip(0, 0);
            c16_drw(cx2 - 192, cy2 - 144, quad_moire);
            c16_flip(1, 0);
            c16_drw(cx2,       cy2 - 144, quad_moire);
            c16_flip(0, 1);
            c16_drw(cx2 - 192, cy2,       quad_moire);
            c16_flip(1, 1);
            c16_drw(cx2,       cy2,       quad_moire);
        }

        /* ---- LAYER C: 3D warp starfield ---- */
        update_and_draw_stars(cx1, cy1);

        /* ---- LAYER D: Real-time 3D rotating morphing geometry ---- */
        render_3d_object(frame, shape_a, shape_b, morph_t);

        /* ---- LAYER E: Classic bouncing sine-wave bitmap scroller ---- */
        draw_scroller(frame);

        frame++;
    }
    return 0;
}
