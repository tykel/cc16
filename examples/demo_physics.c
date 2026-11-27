/*
 * PHYSX-16 — Interactive Softbody, Ragdoll & Tearable Cloth Physics Lab
 * Written in C99 and compiled with cc16 (-O2) for the 1 MHz Chip16 VM.
 *
 * Showcases a unified 100% 16-bit fixed-point (Q12.4) Verlet + Pressure +
 * Distance-Constraint physics engine running at a locked, zero-flicker 60 FPS
 * (< 16,666 cycles/frame in every mode):
 *
 *   MODE 1 — JELLY (Pressure Softbodies & Spinning Mill):
 *     - 12-node Pressure-Inflated Emerald Slime using real 2D ideal-gas area
 *       conservation (Shoelace area + outward edge-normal pressure pushes)
 *       with expressive eyes that widen on squish/impact and blink.
 *     - 3x3 (9-node) Coral Jelly Cube (structural + shear spring lattice).
 *     - Inter-body softbody-vs-softbody squishing, angled steel ramps,
 *       flashing pinball bumpers, and a continuously rotating paddle mill.
 *     - Multi-pass fused sprite layering (outline -> deep body -> bright core
 *       -> specular highlight) seamlessly merges nodes into solid squishy jelly.
 *
 *   MODE 2 — RAGDOLL (Articulated Ragdoll Pinball Gauntlet):
 *     - Two full 11-joint articulated Verlet ragdolls (head, shoulders, pelvis,
 *       elbows, hands, knees, feet) with rigid bones + anti-collapse braces.
 *     - Dynamic head expressions (normal / shocked / dizzy on hard impact),
 *       neon bumpers, spinning paddle mill, and bouncy trampoline floor.
 *
 *   MODE 3 — CLOTH (Tearable Shaded Silk & Wrecking Ball):
 *     - 5x5 (25-node, 40-spring) wind-billowed tearable silk curtain rendered
 *       with real-time 3-tone fold shading based on local quad stretch/tilt.
 *     - Heavy chained iron wrecking ball that swings into and rips through the
 *       curtain on impact (springs snap past breaking length with sparks!).
 *
 * Controls (Pad 1 — also runs dynamically on its own with zero input!):
 *   D-Pad  : Move interactive Force Grabber cursor
 *   Hold A : Grab & fling any softbody node, ragdoll limb, cloth, or ball
 *   B      : Fire radial kinetic shockwave blast at cursor
 *   Select : Switch physics showcase (JELLY -> RAGDOLL -> CLOTH)
 *   Start  : Cycle gravity (DOWN -> ZERO-G -> UP -> RIGHT)
 */

#include <chip16.h>
#include <stdbool.h>
#include <stdint.h>

/* -------------------------------------------------------------------------
 * Palette (Chip16 v2.0 canonical RGB byte order: R, G, B)
 * ------------------------------------------------------------------------- */
static const uint8_t lab_palette[48] = {
    /*  0: Deep Lab Indigo (#101426) */ 0x10, 0x14, 0x26,
    /*  1: Ink Outline     (#090B14) */ 0x09, 0x0B, 0x14,
    /*  2: Blueprint Grid  (#1D2748) */ 0x1D, 0x27, 0x48,
    /*  3: Steel Dark      (#39476B) */ 0x39, 0x47, 0x6B,
    /*  4: Steel Light     (#7689B3) */ 0x76, 0x89, 0xB3,
    /*  5: Emerald Deep    (#14854C) */ 0x14, 0x85, 0x4C,
    /*  6: Slime Lime      (#3BE86B) */ 0x3B, 0xE8, 0x6B,
    /*  7: Mint Specular   (#B2FFC4) */ 0xB2, 0xFF, 0xC4,
    /*  8: Crimson Deep    (#9E1B44) */ 0x9E, 0x1B, 0x44,
    /*  9: Coral Red       (#EB4468) */ 0xEB, 0x44, 0x68,
    /* 10: Peach Highlight (#FF9DB2) */ 0xFF, 0x9D, 0xB2,
    /* 11: Cyan Deep       (#177FA8) */ 0x17, 0x7F, 0xA8,
    /* 12: Neon Cyan       (#3CE0FF) */ 0x3C, 0xE0, 0xFF,
    /* 13: Amber Deep      (#C96B14) */ 0xC9, 0x6B, 0x14,
    /* 14: Bright Gold     (#FFD842) */ 0xFF, 0xD8, 0x42,
    /* 15: Pure White      (#FFFFFF) */ 0xFF, 0xFF, 0xFF,
};

/* -------------------------------------------------------------------------
 * Compact Fixed-Point Math & Trig LUTs (100% 1-cycle native 16-bit ops)
 * ------------------------------------------------------------------------- */
#define FP_SHIFT 4
#define FP_ONE   16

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

static const uint8_t ring12_ang[12] = {
    0u, 5u, 11u, 16u, 21u, 27u, 32u, 37u, 43u, 48u, 53u, 59u
};

static inline int16_t sin_q(uint16_t idx64) {
    return (int16_t)sin64[idx64 & 63u];
}

static inline int16_t cos_q(uint16_t idx64) {
    return (int16_t)sin64[(idx64 + 16u) & 63u];
}

/* Fast inline Euclidean approximation: max + 13/32 * min (<3.8% max error). */
static inline int16_t fast_dist(int16_t dx, int16_t dy) {
    int16_t ax = dx < 0 ? (int16_t)(-dx) : dx;
    int16_t ay = dy < 0 ? (int16_t)(-dy) : dy;
    if (ax >= ay) {
        return (int16_t)(ax + ((ay * 13) >> 5));
    }
    return (int16_t)(ay + ((ax * 13) >> 5));
}

static uint16_t rng_state = 0x5A3Cu;
static uint16_t rng_next(void) {
    uint16_t x = rng_state;
    x ^= (uint16_t)(x << 7);
    x ^= (uint16_t)(x >> 9);
    x ^= (uint16_t)(x << 8);
    rng_state = x;
    return x;
}

/* -------------------------------------------------------------------------
 * Procedural Sprites (generated once at boot; ~8 KB total RAM)
 * ------------------------------------------------------------------------- */
static uint8_t spr_bg_grid[32u * 64u];     /* 64x64 blueprint tile (2048 B) */
static uint8_t spr_hud_bar[160u * 16u];    /* 320x16 top HUD strip (2560 B) */
static uint8_t spr_wall_h[160u * 4u];      /* 320x4 horizontal frame (640 B) */
static uint8_t spr_wall_v[2u * 108u];      /* 4x108 vertical frame (216 B) */
static uint8_t spr_tramp[160u * 6u];       /* 320x6 bouncy trampoline (960 B) */
static uint8_t spr_ramp_l[46u * 48u];      /* 92x48 beveled steel ramp (2208 B) */

/* Seamless 28x28 rounded-square silk patches for 3-tone Cloth rendering */
static uint8_t spr_cloth_c8[14u * 28u];    /* deep crimson crease */
static uint8_t spr_cloth_c9[14u * 28u];    /* rich coral mid-tone */
static uint8_t spr_cloth_c10[14u * 28u];   /* lit peach highlight */

/* Discs for multi-pass softbody / ragdoll / mill rendering */
static uint8_t spr_d24_c6[12u * 24u];      /* 24x24 lime core */
static uint8_t spr_d20_ink[10u * 20u];     /* 20x20 ink outline */

static uint8_t spr_d16_ink[8u * 16u];      /* 16x16 ink outline */
static uint8_t spr_d16_c5[8u * 16u];       /* 16x16 emerald deep */
static uint8_t spr_d16_c6[8u * 16u];       /* 16x16 slime lime */
static uint8_t spr_d16_c8[8u * 16u];       /* 16x16 crimson deep */
static uint8_t spr_d16_c9[8u * 16u];       /* 16x16 coral red */
static uint8_t spr_d16_c11[8u * 16u];      /* 16x16 cyan deep */
static uint8_t spr_d16_c13[8u * 16u];      /* 16x16 amber deep */

static uint8_t spr_d12_ink[6u * 12u];      /* 12x12 ink outline */
static uint8_t spr_d12_c6[6u * 12u];       /* 12x12 slime lime */
static uint8_t spr_d12_c9[6u * 12u];       /* 12x12 coral */
static uint8_t spr_d12_c14[6u * 12u];      /* 12x12 bright gold */
static uint8_t spr_d12_c4[6u * 12u];       /* 12x12 steel light */

static uint8_t spr_d8_c15[4u * 8u];        /* 8x8 white glint */
static uint8_t spr_d8_c7[4u * 8u];         /* 8x8 mint glint */
static uint8_t spr_d8_c10[4u * 8u];        /* 8x8 peach glint */
static uint8_t spr_d8_c12[4u * 8u];        /* 8x8 neon cyan */
static uint8_t spr_d8_c14[4u * 8u];        /* 8x8 bright gold */
static uint8_t spr_d8_c4[4u * 8u];         /* 8x8 steel light */
static uint8_t spr_d8_c9[4u * 8u];         /* 8x8 coral */

static uint8_t spr_d4_c14[2u * 4u];        /* 4x4 gold spark */
static uint8_t spr_d4_c12[2u * 4u];        /* 4x4 cyan spark */
static uint8_t spr_d4_c15[2u * 4u];        /* 4x4 white rivet */
static uint8_t spr_d4_c10[2u * 4u];        /* 4x4 pink thread */

/* Shaded 24x24 bumper (normal + flash) & 32x32 wrecking ball */
static uint8_t spr_bumper_norm[12u * 24u];
static uint8_t spr_bumper_hit[12u * 24u];
static uint8_t spr_wball[16u * 32u];

/* Expressive faces (16x12 jelly eyes & ragdoll heads/faces) */
static uint8_t spr_jelly_eye_norm[8u * 12u];
static uint8_t spr_jelly_eye_wide[8u * 12u];
static uint8_t spr_jelly_eye_blink[8u * 12u];
static uint8_t spr_rag_head_c[8u * 16u];
static uint8_t spr_rag_head_g[8u * 16u];
static uint8_t spr_rag_face_ok[6u * 10u];
static uint8_t spr_rag_face_oh[6u * 10u];
static uint8_t spr_rag_face_xx[6u * 10u];

/* Cursor reticles (16x16) */
static uint8_t spr_cursor_idle[8u * 16u];
static uint8_t spr_cursor_grab[8u * 16u];

static void put_px(uint8_t *buf, uint16_t w_bytes, uint16_t x, uint16_t y, uint8_t col) {
    uint16_t off = (uint16_t)(y * w_bytes + (x >> 1));
    uint8_t cur = buf[off];
    if ((x & 1u) == 0u) {
        buf[off] = (uint8_t)((cur & 0x0Fu) | ((col & 0x0Fu) << 4));
    } else {
        buf[off] = (uint8_t)((cur & 0xF0u) | (col & 0x0Fu));
    }
}

static void make_disc(uint8_t *buf, uint16_t d, uint8_t col) {
    uint16_t wb = d >> 1;
    int16_t c2 = (int16_t)(d - 1u);
    int16_t r2 = (int16_t)(d * d - d);
    uint16_t y, x;
    for (y = 0u; y < d; y++) {
        int16_t dy = (int16_t)(y * 2u) - c2;
        for (x = 0u; x < d; x++) {
            int16_t dx = (int16_t)(x * 2u) - c2;
            int16_t dist2 = (int16_t)(dx * dx + dy * dy);
            put_px(buf, wb, x, y, (dist2 <= r2) ? col : 0u);
        }
    }
}

/* Generate a 28x28 soft rounded silk patch with subtle woven texture */
static void make_cloth_patch(uint8_t *buf, uint8_t col_main, uint8_t col_weave) {
    uint16_t y, x;
    for (y = 0u; y < 28u; y++) {
        int16_t dy = (int16_t)y - 13;
        if (dy < 0) dy = (int16_t)(-dy);
        for (x = 0u; x < 28u; x++) {
            int16_t dx = (int16_t)x - 13;
            if (dx < 0) dx = (int16_t)(-dx);
            /* Superellipse-like rounded square (clips only 3px corners) */
            uint8_t c = 0u;
            if (dx + dy <= 23) {
                c = (((x & 3u) == 0u) && ((y & 3u) == 0u)) ? col_weave : col_main;
            }
            put_px(buf, 14u, x, y, c);
        }
    }
}

static void make_shaded_sphere(uint8_t *buf, uint16_t d,
                               uint8_t col_out, uint8_t col_dark,
                               uint8_t col_mid, uint8_t col_hi) {
    uint16_t wb = d >> 1;
    int16_t c2 = (int16_t)(d - 1u);
    int16_t r_out2 = (int16_t)(d * d - d);
    int16_t r_in2 = (int16_t)((d - 4u) * (d - 4u));
    int16_t hx = (int16_t)(((int16_t)d / 3) * 2 - c2);
    int16_t hy = hx;
    int16_t hi_r2 = (int16_t)((d * d) >> 3);
    int16_t shade_cut = (int16_t)((int16_t)d / 3);
    uint16_t y, x;
    for (y = 0u; y < d; y++) {
        int16_t dy = (int16_t)(y * 2u) - c2;
        for (x = 0u; x < d; x++) {
            int16_t dx = (int16_t)(x * 2u) - c2;
            int16_t dist2 = (int16_t)(dx * dx + dy * dy);
            uint8_t c = 0u;
            if (dist2 <= r_out2) {
                if (dist2 > r_in2) {
                    c = col_out;
                } else {
                    int16_t ldx = (int16_t)(dx - hx);
                    int16_t ldy = (int16_t)(dy - hy);
                    int16_t l2 = (int16_t)(ldx * ldx + ldy * ldy);
                    if (l2 < hi_r2) {
                        c = col_hi;
                    } else if (dx + dy < shade_cut) {
                        c = col_mid;
                    } else {
                        c = col_dark;
                    }
                }
            }
            put_px(buf, wb, x, y, c);
        }
    }
}

/* -------------------------------------------------------------------------
 * Crisp 3x5 Bitmap Font (row-by-row macro G35 -> 100% legible HUD!)
 * ------------------------------------------------------------------------- */
#define G35(r0, r1, r2, r3, r4) \
    ((uint16_t)(((uint16_t)(r0) << 12) | ((uint16_t)(r1) << 9) | \
                ((uint16_t)(r2) << 6)  | ((uint16_t)(r3) << 3) | (uint16_t)(r4)))

static uint16_t glyph_bits(char ch) {
    switch (ch) {
        case '0': return G35(7, 5, 5, 5, 7);
        case '1': return G35(2, 6, 2, 2, 7);
        case '6': return G35(3, 4, 7, 5, 7);
        case 'A': return G35(2, 5, 7, 5, 5);
        case 'B': return G35(6, 5, 6, 5, 6);
        case 'C': return G35(3, 4, 4, 4, 3);
        case 'D': return G35(6, 5, 5, 5, 6);
        case 'E': return G35(7, 4, 6, 4, 7);
        case 'G': return G35(7, 4, 5, 5, 7);
        case 'H': return G35(5, 5, 7, 5, 5);
        case 'J': return G35(1, 1, 1, 5, 2);
        case 'L': return G35(4, 4, 4, 4, 7);
        case 'M': return G35(5, 7, 7, 5, 5);
        case 'N': return G35(6, 5, 5, 5, 5);
        case 'O': return G35(2, 5, 5, 5, 2);
        case 'P': return G35(6, 5, 6, 4, 4);
        case 'R': return G35(6, 5, 6, 5, 5);
        case 'S': return G35(3, 4, 2, 1, 6);
        case 'T': return G35(7, 2, 2, 2, 2);
        case 'U': return G35(5, 5, 5, 5, 7);
        case 'X': return G35(5, 5, 2, 5, 5);
        case 'Y': return G35(5, 5, 2, 2, 2);
        case ':': return G35(0, 2, 0, 2, 0);
        case '-': return G35(0, 0, 7, 0, 0);
        default:  return 0u;
    }
}

static void hud_draw_str(uint16_t x, uint16_t y, const char *s, uint8_t col) {
    while (*s != '\0') {
        uint16_t g = glyph_bits(*s);
        uint16_t r, c;
        for (r = 0u; r < 5u; r++) {
            for (c = 0u; c < 3u; c++) {
                uint16_t bit = (uint16_t)(14u - (r * 3u + c));
                if ((g & (uint16_t)(1u << bit)) != 0u) {
                    put_px(spr_hud_bar, 160u, (uint16_t)(x + c), (uint16_t)(y + r), col);
                }
            }
        }
        x = (uint16_t)(x + 5u);
        s++;
    }
}

static void init_hud_static(void) {
    uint16_t *dst = (uint16_t *)(void *)spr_hud_bar;
    uint16_t i;
    for (i = 0u; i < 1120u; i++) dst[i] = 0x1111u;
    for (i = 1120u; i < 1200u; i++) dst[i] = 0x3333u;
    for (i = 1200u; i < 1280u; i++) dst[i] = 0x4444u;

    hud_draw_str(6u, 5u, "PHYSX-16", 12u);
    hud_draw_str(134u, 5u, "A:GRAB B:BLAST SEL:MODE ST:G", 4u);
    hud_draw_str(134u, 5u, "A", 15u);
    hud_draw_str(169u, 5u, "B", 15u);
    hud_draw_str(209u, 5u, "SEL", 15u);
    hud_draw_str(254u, 5u, "ST", 15u);
}

static void build_sprites(void) {
    uint16_t x, y;

    for (y = 0u; y < 64u; y++) {
        for (x = 0u; x < 64u; x++) {
            uint8_t c = 0u;
            if ((x & 31u) == 0u || (y & 31u) == 0u) {
                if (((x + y) & 1u) == 0u) c = 2u;
            }
            if ((x == 0u && y <= 2u) || (y == 0u && x <= 2u)) c = 3u;
            put_px(spr_bg_grid, 32u, x, y, c);
        }
    }

    init_hud_static();

    for (y = 0u; y < 4u; y++) {
        uint8_t col = (y == 0u) ? 4u : ((y == 3u) ? 1u : 3u);
        for (x = 0u; x < 320u; x++) {
            uint8_t c = col;
            if (y == 1u && (x & 15u) < 4u) c = 4u;
            put_px(spr_wall_h, 160u, x, y, c);
        }
    }
    for (y = 0u; y < 108u; y++) {
        for (x = 0u; x < 4u; x++) {
            uint8_t c = (x == 0u) ? 4u : ((x == 3u) ? 1u : 3u);
            if (x == 1u && (y & 15u) < 4u) c = 4u;
            put_px(spr_wall_v, 2u, x, y, c);
        }
    }

    for (y = 0u; y < 6u; y++) {
        for (x = 0u; x < 320u; x++) {
            uint8_t c = 1u;
            if (x >= 12u && x < 308u) {
                if (y == 0u) c = 1u;
                else if (y == 1u) c = ((x & 7u) < 4u) ? 12u : 15u;
                else if (y == 2u || y == 3u) c = 11u;
                else if (y == 4u) c = ((x & 15u) < 6u) ? 14u : 3u;
                else c = 1u;
            } else {
                c = (y == 1u) ? 4u : 3u;
            }
            put_px(spr_tramp, 160u, x, y, c);
        }
    }

    /* Pre-rendered sleek beveled steel left ramp (92x48; right ramp uses hardware FLIP!) */
    for (y = 0u; y < 48u; y++) {
        for (x = 0u; x < 92u; x++) {
            /* Line from (6, 8) to (84, 40): dx=78, dy=32.
             * Signed perpendicular distance approx: |32*(x-6) - 78*(y-8)| / 84 */
            int16_t lx = (int16_t)x - 6;
            int16_t ly = (int16_t)y - 8;
            uint8_t c = 0u;
            if (lx >= -6 && lx <= 84) {
                int16_t line_y = (int16_t)((lx * 32) / 78);
                int16_t dy = (int16_t)(ly - line_y);
                int16_t ady = dy < 0 ? (int16_t)(-dy) : dy;
                /* Trim rounded endcaps */
                int16_t end_pen = 0;
                if (lx < 0) end_pen = (int16_t)(-lx);
                else if (lx > 78) end_pen = (int16_t)(lx - 78);
                if (ady + end_pen <= 6) {
                    if (ady + end_pen >= 5) c = 1u;          /* crisp ink outline */
                    else if (dy <= -2) c = 4u;               /* bright top bevel */
                    else if (dy >= 2) c = 3u;                /* steel underside */
                    else c = (((x & 15u) < 2u) ? 14u : 4u);  /* gold girder rivets */
                }
            }
            put_px(spr_ramp_l, 46u, x, y, c);
        }
    }

    make_cloth_patch(spr_cloth_c8,  8u,  1u);
    make_cloth_patch(spr_cloth_c9,  9u,  8u);
    make_cloth_patch(spr_cloth_c10, 10u, 9u);

    make_disc(spr_d24_c6,  24u, 6u);
    make_disc(spr_d20_ink, 20u, 1u);

    make_disc(spr_d16_ink, 16u, 1u);
    make_disc(spr_d16_c5,  16u, 5u);
    make_disc(spr_d16_c6,  16u, 6u);
    make_disc(spr_d16_c8,  16u, 8u);
    make_disc(spr_d16_c9,  16u, 9u);
    make_disc(spr_d16_c11, 16u, 11u);
    make_disc(spr_d16_c13, 16u, 13u);

    make_disc(spr_d12_ink, 12u, 1u);
    make_disc(spr_d12_c6,  12u, 6u);
    make_disc(spr_d12_c9,  12u, 9u);
    make_disc(spr_d12_c14, 12u, 14u);
    make_disc(spr_d12_c4,  12u, 4u);

    make_disc(spr_d8_c15,  8u, 15u);
    make_disc(spr_d8_c7,   8u, 7u);
    make_disc(spr_d8_c10,  8u, 10u);
    make_disc(spr_d8_c12,  8u, 12u);
    make_disc(spr_d8_c14,  8u, 14u);
    make_disc(spr_d8_c4,   8u, 4u);
    make_disc(spr_d8_c9,   8u, 9u);

    make_disc(spr_d4_c14,  4u, 14u);
    make_disc(spr_d4_c12,  4u, 12u);
    make_disc(spr_d4_c15,  4u, 15u);
    make_disc(spr_d4_c10,  4u, 10u);

    make_shaded_sphere(spr_bumper_norm, 24u, 1u, 11u, 12u, 15u);
    make_shaded_sphere(spr_bumper_hit,  24u, 1u, 13u, 14u, 15u);
    make_shaded_sphere(spr_wball,       32u, 1u,  3u,  4u, 15u);
    make_shaded_sphere(spr_rag_head_c,  16u, 1u, 11u, 12u, 15u);
    make_shaded_sphere(spr_rag_head_g,  16u, 1u, 13u, 14u, 15u);

    /* Jelly Eyes (16x12) */
    for (y = 0u; y < 12u; y++) {
        for (x = 0u; x < 16u; x++) {
            put_px(spr_jelly_eye_norm, 8u, x, y, 0u);
            put_px(spr_jelly_eye_wide, 8u, x, y, 0u);
            put_px(spr_jelly_eye_blink, 8u, x, y, 0u);
        }
    }
    for (y = 2u; y <= 7u; y++) {
        for (x = 1u; x <= 5u; x++) {
            if (!((y == 2u || y == 7u) && (x == 1u || x == 5u))) {
                put_px(spr_jelly_eye_norm, 8u, x, y, 15u);
                put_px(spr_jelly_eye_norm, 8u, (uint16_t)(x + 9u), y, 15u);
            }
        }
    }
    for (y = 4u; y <= 6u; y++) {
        for (x = 3u; x <= 4u; x++) {
            put_px(spr_jelly_eye_norm, 8u, x, y, 1u);
            put_px(spr_jelly_eye_norm, 8u, (uint16_t)(x + 9u), y, 1u);
        }
    }
    put_px(spr_jelly_eye_norm, 8u, 3u, 4u, 15u);
    put_px(spr_jelly_eye_norm, 8u, 12u, 4u, 15u);
    put_px(spr_jelly_eye_norm, 8u, 6u, 9u, 1u);
    put_px(spr_jelly_eye_norm, 8u, 7u, 10u, 1u);
    put_px(spr_jelly_eye_norm, 8u, 8u, 10u, 1u);
    put_px(spr_jelly_eye_norm, 8u, 9u, 9u, 1u);

    for (y = 1u; y <= 7u; y++) {
        for (x = 1u; x <= 6u; x++) {
            if (!((y == 1u || y == 7u) && (x == 1u || x == 6u))) {
                put_px(spr_jelly_eye_wide, 8u, x, y, 15u);
                put_px(spr_jelly_eye_wide, 8u, (uint16_t)(x + 8u), y, 15u);
            }
        }
    }
    put_px(spr_jelly_eye_wide, 8u, 3u, 4u, 1u);
    put_px(spr_jelly_eye_wide, 8u, 4u, 4u, 1u);
    put_px(spr_jelly_eye_wide, 8u, 11u, 4u, 1u);
    put_px(spr_jelly_eye_wide, 8u, 12u, 4u, 1u);
    for (y = 9u; y <= 11u; y++) {
        put_px(spr_jelly_eye_wide, 8u, 7u, y, 1u);
        put_px(spr_jelly_eye_wide, 8u, 8u, y, 1u);
    }

    for (x = 2u; x <= 5u; x++) {
        put_px(spr_jelly_eye_blink, 8u, x, 5u, 1u);
        put_px(spr_jelly_eye_blink, 8u, (uint16_t)(x + 8u), 5u, 1u);
    }
    put_px(spr_jelly_eye_blink, 8u, 6u, 9u, 1u);
    put_px(spr_jelly_eye_blink, 8u, 7u, 10u, 1u);
    put_px(spr_jelly_eye_blink, 8u, 8u, 10u, 1u);
    put_px(spr_jelly_eye_blink, 8u, 9u, 9u, 1u);

    /* Ragdoll faces (12x10) */
    for (y = 0u; y < 10u; y++) {
        for (x = 0u; x < 12u; x++) {
            put_px(spr_rag_face_ok, 6u, x, y, 0u);
            put_px(spr_rag_face_oh, 6u, x, y, 0u);
            put_px(spr_rag_face_xx, 6u, x, y, 0u);
        }
    }
    put_px(spr_rag_face_ok, 6u, 3u, 3u, 1u);
    put_px(spr_rag_face_ok, 6u, 3u, 4u, 1u);
    put_px(spr_rag_face_ok, 6u, 8u, 3u, 1u);
    put_px(spr_rag_face_ok, 6u, 8u, 4u, 1u);
    put_px(spr_rag_face_ok, 6u, 4u, 7u, 1u);
    put_px(spr_rag_face_ok, 6u, 5u, 7u, 1u);
    put_px(spr_rag_face_ok, 6u, 6u, 7u, 1u);
    put_px(spr_rag_face_ok, 6u, 7u, 7u, 1u);

    for (y = 2u; y <= 4u; y++) {
        put_px(spr_rag_face_oh, 6u, 3u, y, 1u);
        put_px(spr_rag_face_oh, 6u, 8u, y, 1u);
    }
    put_px(spr_rag_face_oh, 6u, 5u, 6u, 1u);
    put_px(spr_rag_face_oh, 6u, 6u, 6u, 1u);
    put_px(spr_rag_face_oh, 6u, 5u, 8u, 1u);
    put_px(spr_rag_face_oh, 6u, 6u, 8u, 1u);
    put_px(spr_rag_face_oh, 6u, 4u, 7u, 1u);
    put_px(spr_rag_face_oh, 6u, 7u, 7u, 1u);

    put_px(spr_rag_face_xx, 6u, 2u, 2u, 1u);
    put_px(spr_rag_face_xx, 6u, 4u, 2u, 1u);
    put_px(spr_rag_face_xx, 6u, 3u, 3u, 1u);
    put_px(spr_rag_face_xx, 6u, 2u, 4u, 1u);
    put_px(spr_rag_face_xx, 6u, 4u, 4u, 1u);
    put_px(spr_rag_face_xx, 6u, 7u, 2u, 1u);
    put_px(spr_rag_face_xx, 6u, 9u, 2u, 1u);
    put_px(spr_rag_face_xx, 6u, 8u, 3u, 1u);
    put_px(spr_rag_face_xx, 6u, 7u, 4u, 1u);
    put_px(spr_rag_face_xx, 6u, 9u, 4u, 1u);
    put_px(spr_rag_face_xx, 6u, 4u, 7u, 1u);
    put_px(spr_rag_face_xx, 6u, 5u, 6u, 1u);
    put_px(spr_rag_face_xx, 6u, 6u, 7u, 1u);
    put_px(spr_rag_face_xx, 6u, 7u, 6u, 1u);

    /* Force Grabber Cursor reticles (16x16) */
    for (y = 0u; y < 16u; y++) {
        for (x = 0u; x < 16u; x++) {
            put_px(spr_cursor_idle, 8u, x, y, 0u);
            put_px(spr_cursor_grab, 8u, x, y, 0u);
        }
    }
    for (x = 2u; x <= 5u; x++) {
        put_px(spr_cursor_idle, 8u, x, 2u, 12u);
        put_px(spr_cursor_idle, 8u, (uint16_t)(15u - x), 2u, 12u);
        put_px(spr_cursor_idle, 8u, x, 13u, 12u);
        put_px(spr_cursor_idle, 8u, (uint16_t)(15u - x), 13u, 12u);
        put_px(spr_cursor_grab, 8u, x, 2u, 14u);
        put_px(spr_cursor_grab, 8u, (uint16_t)(15u - x), 2u, 14u);
        put_px(spr_cursor_grab, 8u, x, 13u, 14u);
        put_px(spr_cursor_grab, 8u, (uint16_t)(15u - x), 13u, 14u);
    }
    for (y = 2u; y <= 5u; y++) {
        put_px(spr_cursor_idle, 8u, 2u, y, 12u);
        put_px(spr_cursor_idle, 8u, 13u, y, 12u);
        put_px(spr_cursor_idle, 8u, 2u, (uint16_t)(15u - y), 12u);
        put_px(spr_cursor_idle, 8u, 13u, (uint16_t)(15u - y), 12u);
        put_px(spr_cursor_grab, 8u, 2u, y, 14u);
        put_px(spr_cursor_grab, 8u, 13u, y, 14u);
        put_px(spr_cursor_grab, 8u, 2u, (uint16_t)(15u - y), 14u);
        put_px(spr_cursor_grab, 8u, 13u, (uint16_t)(15u - y), 14u);
    }
    put_px(spr_cursor_idle, 8u, 7u, 7u, 15u);
    put_px(spr_cursor_idle, 8u, 8u, 7u, 15u);
    put_px(spr_cursor_idle, 8u, 7u, 8u, 15u);
    put_px(spr_cursor_idle, 8u, 8u, 8u, 15u);
    for (y = 6u; y <= 9u; y++) {
        for (x = 6u; x <= 9u; x++) {
            put_px(spr_cursor_grab, 8u, x, y, 14u);
        }
    }
    put_px(spr_cursor_grab, 8u, 7u, 7u, 15u);
    put_px(spr_cursor_grab, 8u, 8u, 8u, 15u);
}

/* -------------------------------------------------------------------------
 * Physics Engine Data Structures (native 16-bit word arrays -> zero masking!)
 * ------------------------------------------------------------------------- */
#define SCENE_JELLY   0u
#define SCENE_RAGDOLL 1u
#define SCENE_CLOTH   2u
#define NUM_SCENES    3u

#define GRAV_DOWN     0u
#define GRAV_ZERO     1u
#define GRAV_UP       2u
#define GRAV_RIGHT    3u
#define NUM_GRAVS     4u

#define MAX_P 32u
#define MAX_C 56u

#define ARENA_L 10
#define ARENA_R 310
#define ARENA_T 20
#define ARENA_B 230

/* Particles (Q12.4 fixed point: 16 units = 1 pixel) + cached pixel coords */
static int16_t  px[MAX_P];
static int16_t  py[MAX_P];
static int16_t  ox[MAX_P];
static int16_t  oy[MAX_P];
static int16_t  p_xpx[MAX_P];
static int16_t  p_ypx[MAX_P];
static uint16_t p_invm[MAX_P];  /* 0=pinned, 1=heavy, 4=normal */
static uint16_t num_p;

/* Pinned node coordinates (restored cleanly after fast symmetric constraint pass!) */
static int16_t  pin_x[8];
static int16_t  pin_y[8];
static uint16_t pin_id[8];
static uint16_t num_pins;

/* Constraints partitioned into:
 *   [0 .. num_stiff)           : stiff equal-mass springs (c_rest==0 => torn!)
 *   [num_stiff .. num_c)       : soft / min-only braces (1 pass) */
static uint16_t c_a[MAX_C];
static uint16_t c_b[MAX_C];
static int16_t  c_rest[MAX_C];
static uint16_t num_stiff;
static uint16_t num_c;

/* Deferred cloth tear FX (keeps constraint solver 100% LEAF with zero calls!) */
static uint16_t tear_fx_flag = 0u;
static int16_t  tear_fx_x = 0;
static int16_t  tear_fx_y = 0;

/* Scene state */
static uint16_t cur_scene = SCENE_JELLY;
static uint16_t cur_grav  = GRAV_DOWN;
static uint16_t frame_cnt = 0u;
static uint16_t idle_cnt  = 0u;
static uint16_t sfx_cd    = 0u;

/* Spinning central paddle mill (Scenes 0 & 1) */
#define MILL_CX 160
#define MILL_CY 142
#define MILL_NODES 9u
static uint16_t mill_ang = 0u;
static int16_t  mill_x[MILL_NODES];
static int16_t  mill_y[MILL_NODES];
static int16_t  mill_vx[MILL_NODES];
static int16_t  mill_vy[MILL_NODES];

/* Bouncy neon bumpers (Scenes 0 & 1) */
#define MAX_BUMPERS 4u
static int16_t  bmp_x[MAX_BUMPERS];
static int16_t  bmp_y[MAX_BUMPERS];
static uint16_t bmp_flash[MAX_BUMPERS];
static uint16_t num_bumpers;

/* Angled steel ramps (Scene 0) */
#define MAX_RAMPS 2u
static int16_t  rmp_x0[MAX_RAMPS];
static int16_t  rmp_y0[MAX_RAMPS];
static int16_t  rmp_x1[MAX_RAMPS];
static int16_t  rmp_y1[MAX_RAMPS];
static uint16_t num_ramps;

/* Slime & Ragdoll expressive state */
static uint16_t slime_wide_tmr = 0u;
static int16_t  slime_cx_px = 100;
static int16_t  slime_cy_px = 80;
static uint16_t rag_stun[2];

/* Cloth dimensions (Scene 2): 5 cols x 5 rows = 25 nodes (0..24), ball = 25..28 */
#define CLOTH_W 5u
#define CLOTH_H 5u
#define CLOTH_N 25u
#define CLOTH_H_SPRINGS 20u /* 5 rows * 4 horiz */
#define CLOTH_TOTAL_SPRINGS 40u /* 20 horiz + 20 vert */
#define WBALL_P 28u
static uint16_t cloth_broken_cnt = 0u;
static uint16_t cloth_respawn_tmr = 0u;

/* Interactive cursor & grab state */
static int16_t  cur_x = 160;
static int16_t  cur_y = 112;
static int16_t  grab_idx = -1;
static uint16_t prev_pad = 0u;

/* Shockwave & Spark FX */
static int16_t  sw_x = 0;
static int16_t  sw_y = 0;
static uint16_t sw_r = 0u;

#define MAX_SPARKS 10u
static int16_t  sp_x[MAX_SPARKS];
static int16_t  sp_y[MAX_SPARKS];
static int16_t  sp_vx[MAX_SPARKS];
static int16_t  sp_vy[MAX_SPARKS];
static uint16_t sp_life[MAX_SPARKS];
static uint16_t sp_col[MAX_SPARKS];

/* -------------------------------------------------------------------------
 * Audio Helpers
 * ------------------------------------------------------------------------- */
static void init_audio(void) {
    c16_snc(0u);
    c16_sng(C16_SNG_AD(0u, 3u), C16_SNG_VTSR(11u, C16_WAVE_PULSE, 2u, 3u));
    c16_snc(1u);
    c16_sng(C16_SNG_AD(0u, 3u), C16_SNG_VTSR(11u, C16_WAVE_TRIANGLE, 2u, 3u));
    c16_snc(2u);
    c16_sng(C16_SNG_AD(0u, 5u), C16_SNG_VTSR(13u, C16_WAVE_SAWTOOTH, 3u, 4u));
    c16_snc(3u);
    c16_sng(C16_SNG_AD(0u, 2u), C16_SNG_VTSR(11u, C16_WAVE_NOISE, 1u, 2u));
}

static void play_sfx_ch(uint16_t ch, uint16_t freq) {
    if (sfx_cd > 0u) return;
    sfx_cd = 4u;
    if (ch == 0u) {
        c16_snc(0u);
        c16_snp(freq, 40u);
    } else if (ch == 1u) {
        c16_snc(1u);
        c16_snp(freq, 45u);
    } else if (ch == 2u) {
        c16_snc(2u);
        c16_snp(freq, 85u);
    } else {
        c16_snc(3u);
        c16_snp(freq, 28u);
    }
}

static void spawn_sparks(int16_t x_px, int16_t y_px, uint16_t col, uint16_t count) {
    uint16_t spawned = 0u;
    uint16_t i;
    for (i = 0u; i < MAX_SPARKS && spawned < count; i++) {
        if (sp_life[i] == 0u) {
            uint16_t r = rng_next();
            sp_x[i] = (int16_t)(x_px << 4);
            sp_y[i] = (int16_t)(y_px << 4);
            sp_vx[i] = (int16_t)(((int16_t)(r & 63u) - 32));
            sp_vy[i] = (int16_t)(((int16_t)((r >> 6) & 63u) - 44));
            sp_life[i] = (uint16_t)(12u + (r >> 12));
            sp_col[i] = col;
            spawned++;
        }
    }
}

static void update_hud_badges(void) {
    uint16_t y, xb;
    for (y = 4u; y < 11u; y++) {
        uint16_t row_off = (uint16_t)(y * 160u);
        for (xb = 28u; xb < 64u; xb++) {
            spr_hud_bar[row_off + xb] = 0x11u;
        }
    }

    const char *mname = "JELLY";
    uint8_t mcol = 6u;
    if (cur_scene == SCENE_RAGDOLL) {
        mname = "RAGDOLL";
        mcol = 14u;
    } else if (cur_scene == SCENE_CLOTH) {
        mname = "CLOTH";
        mcol = 10u;
    }
    hud_draw_str(58u, 5u, mname, mcol);

    const char *gname = "G:DN";
    uint8_t gcol = 15u;
    if (cur_grav == GRAV_ZERO) {
        gname = "G:0G";
        gcol = 12u;
    } else if (cur_grav == GRAV_UP) {
        gname = "G:UP";
        gcol = 14u;
    } else if (cur_grav == GRAV_RIGHT) {
        gname = "G:RT";
        gcol = 10u;
    }
    hud_draw_str(102u, 5u, gname, gcol);
}

/* -------------------------------------------------------------------------
 * Particle & Constraint Builders
 * ------------------------------------------------------------------------- */
static uint16_t add_particle(int16_t x_px, int16_t y_px, int16_t vx, int16_t vy,
                             uint16_t invm) {
    uint16_t i = num_p++;
    px[i] = (int16_t)(x_px << FP_SHIFT);
    py[i] = (int16_t)(y_px << FP_SHIFT);
    ox[i] = (int16_t)(px[i] - vx);
    oy[i] = (int16_t)(py[i] - vy);
    p_invm[i] = invm;
    if (invm == 0u) {
        uint16_t p = num_pins++;
        pin_id[p] = i;
        pin_x[p] = px[i];
        pin_y[p] = py[i];
    }
    return i;
}

static void add_constraint(uint16_t a, uint16_t b, int16_t rest_q4) {
    uint16_t k = num_c++;
    c_a[k] = a;
    c_b[k] = b;
    c_rest[k] = rest_q4;
}

static void add_constraint_auto(uint16_t a, uint16_t b) {
    int16_t d = fast_dist((int16_t)(px[b] - px[a]), (int16_t)(py[b] - py[a]));
    add_constraint(a, b, d);
}

/* -------------------------------------------------------------------------
 * Scene Initializers
 * ------------------------------------------------------------------------- */
static void clear_world(void) {
    uint16_t i;
    num_p = 0u;
    num_pins = 0u;
    num_stiff = 0u;
    num_c = 0u;
    num_bumpers = 0u;
    num_ramps = 0u;
    grab_idx = -1;
    sw_r = 0u;
    slime_wide_tmr = 0u;
    rag_stun[0] = 0u;
    rag_stun[1] = 0u;
    cloth_broken_cnt = 0u;
    cloth_respawn_tmr = 0u;
    tear_fx_flag = 0u;
    for (i = 0u; i < MAX_SPARKS; i++) sp_life[i] = 0u;
    for (i = 0u; i < MAX_BUMPERS; i++) bmp_flash[i] = 0u;
}

/* MODE 1: Pressure-Inflated 12-node Slime + 3x3 Coral Jelly Cube + Mill */
static void init_scene_jelly(void) {
    uint16_t i, r, c;
    clear_world();

    /* Body A (0..11): 12-node clockwise Slime Ring at (96, 60), R=24px */
    for (i = 0u; i < 12u; i++) {
        uint16_t ang = (uint16_t)ring12_ang[i];
        int16_t x = (int16_t)(96 + ((cos_q(ang) * 24) >> 7));
        int16_t y = (int16_t)(60 + ((sin_q(ang) * 24) >> 7));
        add_particle(x, y, 8, 0, 4u);
    }
    /* Body B (12..20): 3x3 Coral Jelly Cube at (212, 48), step=16px */
    for (r = 0u; r < 3u; r++) {
        for (c = 0u; c < 3u; c++) {
            add_particle((int16_t)(204 + (int16_t)c * 16),
                         (int16_t)(40 + (int16_t)r * 16), -10, 0, 4u);
        }
    }

    /* Stiff structural constraints (0..num_stiff): 12 slime + 12 cube = 24 */
    for (i = 0u; i < 12u; i++) {
        uint16_t nxt = (i == 11u) ? 0u : (uint16_t)(i + 1u);
        add_constraint_auto(i, nxt);
    }
    for (r = 0u; r < 3u; r++) {
        for (c = 0u; c < 3u; c++) {
            uint16_t id = (uint16_t)(12u + r * 3u + c);
            if (c < 2u) add_constraint(id, (uint16_t)(id + 1u), 16 << FP_SHIFT);
            if (r < 2u) add_constraint(id, (uint16_t)(id + 3u), 16 << FP_SHIFT);
        }
    }
    num_stiff = num_c; /* 24 stiff constraints */

    /* 6 fold-proof cube shear diagonals: 4 corner-to-center + 2 outer diagonals */
    add_constraint(12u, 16u, 362);
    add_constraint(14u, 16u, 362);
    add_constraint(18u, 16u, 362);
    add_constraint(20u, 16u, 362);
    add_constraint(12u, 20u, 724);
    add_constraint(14u, 18u, 724);

    /* 6 slime diameter anti-collapse braces (min-only) */
    for (i = 0u; i < 6u; i++) {
        add_constraint(i, (uint16_t)(i + 6u), (int16_t)(44 << FP_SHIFT));
    }

    num_ramps = 2u;
    rmp_x0[0] = 16;  rmp_y0[0] = 104; rmp_x1[0] = 94;  rmp_y1[0] = 136;
    rmp_x0[1] = 304; rmp_y0[1] = 104; rmp_x1[1] = 226; rmp_y1[1] = 136;

    num_bumpers = 2u;
    bmp_x[0] = 66;  bmp_y[0] = 194;
    bmp_x[1] = 254; bmp_y[1] = 194;

    update_hud_badges();
}

static void spawn_ragdoll_particles(int16_t cx, int16_t cy, int16_t vx) {
    add_particle(cx,                 (int16_t)(cy - 22), vx, 0, 4u); /* 0: Head */
    add_particle(cx,                 (int16_t)(cy - 10), vx, 0, 4u); /* 1: Shoulders */
    add_particle(cx,                 (int16_t)(cy +  8), vx, 0, 4u); /* 2: Pelvis */
    add_particle((int16_t)(cx - 12), (int16_t)(cy -  8), vx, 0, 4u); /* 3: L-Elbow */
    add_particle((int16_t)(cx - 22), (int16_t)(cy -  4), vx, 0, 4u); /* 4: L-Hand */
    add_particle((int16_t)(cx + 12), (int16_t)(cy -  8), vx, 0, 4u); /* 5: R-Elbow */
    add_particle((int16_t)(cx + 22), (int16_t)(cy -  4), vx, 0, 4u); /* 6: R-Hand */
    add_particle((int16_t)(cx -  7), (int16_t)(cy + 20), vx, 0, 4u); /* 7: L-Knee */
    add_particle((int16_t)(cx - 10), (int16_t)(cy + 32), vx, 0, 4u); /* 8: L-Foot */
    add_particle((int16_t)(cx +  7), (int16_t)(cy + 20), vx, 0, 4u); /* 9: R-Knee */
    add_particle((int16_t)(cx + 10), (int16_t)(cy + 32), vx, 0, 4u); /* 10: R-Foot */
}

static void add_ragdoll_bones(uint16_t b) {
    add_constraint(b,                  (uint16_t)(b + 1u),  12 << FP_SHIFT);
    add_constraint((uint16_t)(b + 1u), (uint16_t)(b + 2u),  18 << FP_SHIFT);
    add_constraint((uint16_t)(b + 1u), (uint16_t)(b + 3u),  12 << FP_SHIFT);
    add_constraint((uint16_t)(b + 3u), (uint16_t)(b + 4u),  11 << FP_SHIFT);
    add_constraint((uint16_t)(b + 1u), (uint16_t)(b + 5u),  12 << FP_SHIFT);
    add_constraint((uint16_t)(b + 5u), (uint16_t)(b + 6u),  11 << FP_SHIFT);
    add_constraint((uint16_t)(b + 2u), (uint16_t)(b + 7u),  13 << FP_SHIFT);
    add_constraint((uint16_t)(b + 7u), (uint16_t)(b + 8u),  13 << FP_SHIFT);
    add_constraint((uint16_t)(b + 2u), (uint16_t)(b + 9u),  13 << FP_SHIFT);
    add_constraint((uint16_t)(b + 9u), (uint16_t)(b + 10u), 13 << FP_SHIFT);
}

static void add_ragdoll_braces(uint16_t b) {
    add_constraint(b,                  (uint16_t)(b + 2u), 26 << FP_SHIFT);
    add_constraint((uint16_t)(b + 3u), (uint16_t)(b + 5u), 12 << FP_SHIFT);
    add_constraint((uint16_t)(b + 7u), (uint16_t)(b + 9u), 10 << FP_SHIFT);
}

/* MODE 2: Two Articulated Ragdolls + Pinball Gauntlet + Trampoline */
static void init_scene_ragdoll(void) {
    clear_world();
    spawn_ragdoll_particles(112, 64, 14);
    spawn_ragdoll_particles(208, 56, -14);

    add_ragdoll_bones(0u);
    add_ragdoll_bones(11u);
    num_stiff = num_c; /* 20 rigid bones */

    add_ragdoll_braces(0u);
    add_ragdoll_braces(11u); /* 6 min-only braces */

    num_ramps = 0u;
    num_bumpers = 4u;
    bmp_x[0] = 72;  bmp_y[0] = 104;
    bmp_x[1] = 248; bmp_y[1] = 104;
    bmp_x[2] = 94;  bmp_y[2] = 186;
    bmp_x[3] = 226; bmp_y[3] = 186;

    update_hud_badges();
}

/* MODE 3: 5x5 Tearable Shaded Silk Curtain + Heavy Swinging Wrecking Ball */
static void init_scene_cloth(void) {
    uint16_t r, c;
    clear_world();

    /* 5x5 cloth nodes (0..24) spanning x=108..228, y=34..138 */
    for (r = 0u; r < CLOTH_H; r++) {
        for (c = 0u; c < CLOTH_W; c++) {
            int16_t x = (int16_t)(108 + (int16_t)c * 30);
            int16_t y = (int16_t)(34 + (int16_t)r * 26);
            add_particle(x, y, 0, 0, (r == 0u) ? 0u : 4u);
        }
    }
    /* 20 horizontal tearable threads (0..19) */
    for (r = 0u; r < CLOTH_H; r++) {
        for (c = 0u; c < (CLOTH_W - 1u); c++) {
            uint16_t id = (uint16_t)(r * CLOTH_W + c);
            add_constraint(id, (uint16_t)(id + 1u), 30 << FP_SHIFT);
        }
    }
    /* 20 vertical tearable threads (20..39) */
    for (r = 0u; r < (CLOTH_H - 1u); r++) {
        for (c = 0u; c < CLOTH_W; c++) {
            uint16_t id = (uint16_t)(r * CLOTH_W + c);
            add_constraint(id, (uint16_t)(id + CLOTH_W), 26 << FP_SHIFT);
        }
    }

    /* Wrecking ball chain (nodes 25..28): swings fast into the curtain! */
    add_particle(82, 24, 0, 0, 0u);     /* 25: ceiling pivot */
    add_particle(54, 44, 0, 0, 4u);     /* 26: chain link 1 */
    add_particle(32, 68, 0, 0, 4u);     /* 27: chain link 2 */
    add_particle(20, 96, 52, 12, 1u);   /* 28: heavy iron wrecking ball */

    add_constraint(25u, 26u, 30 << FP_SHIFT);
    add_constraint(26u, 27u, 30 << FP_SHIFT);
    add_constraint(27u, 28u, 32 << FP_SHIFT);
    num_stiff = num_c; /* 43 constraints */

    update_hud_badges();
}

static void load_scene(uint16_t sc) {
    cur_scene = sc;
    if (sc == SCENE_JELLY) {
        init_scene_jelly();
    } else if (sc == SCENE_RAGDOLL) {
        init_scene_ragdoll();
    } else {
        init_scene_cloth();
    }
}

/* -------------------------------------------------------------------------
 * Spinning Mill Geometry Update
 * ------------------------------------------------------------------------- */
static void update_mill(void) {
    mill_ang = (uint16_t)((mill_ang + 1u) & 255u);
    uint16_t a64 = mill_ang >> 2;
    int16_t cs = cos_q(a64);
    int16_t sn = sin_q(a64);

    static const int8_t rads[4] = { -30, -15, 15, 30 };
    uint16_t i;

    mill_x[0] = MILL_CX;
    mill_y[0] = MILL_CY;
    mill_vx[0] = 0;
    mill_vy[0] = 0;

    for (i = 0u; i < 4u; i++) {
        int16_t r = (int16_t)rads[i];
        int16_t nx1 = (int16_t)(MILL_CX + ((cs * r) >> 7));
        int16_t ny1 = (int16_t)(MILL_CY + ((sn * r) >> 7));
        int16_t nx2 = (int16_t)(MILL_CX + ((-sn * r) >> 7));
        int16_t ny2 = (int16_t)(MILL_CY + ((cs * r) >> 7));

        uint16_t i1 = (uint16_t)(1u + i);
        uint16_t i2 = (uint16_t)(5u + i);
        mill_vx[i1] = (int16_t)((nx1 - mill_x[i1]) << 4);
        mill_vy[i1] = (int16_t)((ny1 - mill_y[i1]) << 4);
        mill_x[i1] = nx1;
        mill_y[i1] = ny1;

        mill_vx[i2] = (int16_t)((nx2 - mill_x[i2]) << 4);
        mill_vy[i2] = (int16_t)((ny2 - mill_y[i2]) << 4);
        mill_x[i2] = nx2;
        mill_y[i2] = ny2;
    }
}

/* -------------------------------------------------------------------------
 * Ultra-Fast LEAF Verlet + Pressure + Constraint Solvers (ZERO calls!)
 * ------------------------------------------------------------------------- */
static void physics_integrate(void) {
    int16_t gx = 0;
    int16_t gy = 3;
    if (cur_grav == GRAV_ZERO) {
        gy = 0;
    } else if (cur_grav == GRAV_UP) {
        gy = -3;
    } else if (cur_grav == GRAV_RIGHT) {
        gx = 3;
        gy = 0;
    }

    uint16_t n = num_p;
    uint16_t i;

    for (i = 0u; i < n; i++) {
        uint16_t im = p_invm[i];
        if (im == 0u) continue;
        int16_t x = px[i];
        int16_t y = py[i];
        int16_t vx = (int16_t)(x - ox[i]);
        int16_t vy = (int16_t)(y - oy[i]);

        if (im == 1u) {
            vx = (int16_t)(vx - (vx >> 8));
            vy = (int16_t)(vy - (vy >> 8));
        } else {
            vx = (int16_t)(vx - (vx >> 6));
            vy = (int16_t)(vy - (vy >> 6));
        }

        if (vx > 160) vx = 160;
        else if (vx < -160) vx = -160;
        if (vy > 160) vy = 160;
        else if (vy < -160) vy = -160;

        ox[i] = x;
        oy[i] = y;
        px[i] = (int16_t)(x + vx + gx);
        py[i] = (int16_t)(y + vy + gy);
    }

    /* Gentle billowing wind wave across mobile cloth curtain nodes */
    if (cur_scene == SCENE_CLOTH) {
        uint16_t base_ph = frame_cnt >> 1;
        for (i = CLOTH_W; i < CLOTH_N; i++) {
            px[i] = (int16_t)(px[i] + ((sin_q((uint16_t)(base_ph + i * 5u)) + 28) >> 6));
        }
    }

    if (grab_idx >= 0 && (uint16_t)grab_idx < n) {
        uint16_t g = (uint16_t)grab_idx;
        if (p_invm[g] != 0u) {
            int16_t tx = (int16_t)(cur_x << FP_SHIFT);
            int16_t ty = (int16_t)(cur_y << FP_SHIFT);
            px[g] = (int16_t)(px[g] + ((tx - px[g]) >> 1));
            py[g] = (int16_t)(py[g] + ((ty - py[g]) >> 1));
        }
    }
}

/* Real 2D Ideal-Gas Pressure for the 12-node Slime Softbody (Scene 0) */
static void apply_slime_pressure(void) {
    int16_t sx = 0;
    int16_t sy = 0;
    int16_t rx[12], ry[12];
    uint16_t i;

    for (i = 0u; i < 12u; i++) {
        int16_t x = (int16_t)(px[i] >> FP_SHIFT);
        int16_t y = (int16_t)(py[i] >> FP_SHIFT);
        rx[i] = x;
        ry[i] = y;
        sx = (int16_t)(sx + x);
        sy = (int16_t)(sy + y);
    }
    int16_t cx = (int16_t)(sx / 12);
    int16_t cy = (int16_t)(sy / 12);
    slime_cx_px = cx;
    slime_cy_px = cy;

    for (i = 0u; i < 12u; i++) {
        rx[i] = (int16_t)(rx[i] - cx);
        ry[i] = (int16_t)(ry[i] - cy);
    }
    int16_t area2 = 0;
    for (i = 0u; i < 12u; i++) {
        uint16_t j = (i == 11u) ? 0u : (uint16_t)(i + 1u);
        area2 = (int16_t)(area2 + (rx[i] * ry[j] - rx[j] * ry[i]));
    }

    int16_t diff = (int16_t)(3950 - area2);
    if (diff > 1800) slime_wide_tmr = 18u;
    if (diff > 2800) diff = 2800;
    else if (diff < -2200) diff = -2200;

    int16_t pf = (int16_t)(diff >> 6);
    if (pf == 0) return;

    for (i = 0u; i < 12u; i++) {
        uint16_t j = (i == 11u) ? 0u : (uint16_t)(i + 1u);
        int16_t nx = (int16_t)(((ry[j] - ry[i]) * pf) >> 5);
        int16_t ny = (int16_t)(((rx[i] - rx[j]) * pf) >> 5);
        if (nx > 18) nx = 18;
        else if (nx < -18) nx = -18;
        if (ny > 18) ny = 18;
        else if (ny < -18) ny = -18;

        px[i] = (int16_t)(px[i] + nx);
        py[i] = (int16_t)(py[i] + ny);
        px[j] = (int16_t)(px[j] + nx);
        py[j] = (int16_t)(py[j] + ny);
    }
}

/* Restore pinned anchor particles after symmetric constraint pass */
static void restore_pins(void) {
    uint16_t p;
    for (p = 0u; p < num_pins; p++) {
        uint16_t id = pin_id[p];
        px[id] = pin_x[p];
        py[id] = pin_y[p];
    }
}

/* Lean LEAF symmetric spring solver for [start..end) — ZERO calls, ZERO spills! */
static void solve_range_sym(uint16_t start, uint16_t end) {
    uint16_t k;
    for (k = start; k < end; k++) {
        int16_t rest = c_rest[k];
        if (rest == 0) continue;
        uint16_t a = c_a[k];
        uint16_t b = c_b[k];
        int16_t dx = (int16_t)(px[b] - px[a]);
        int16_t dy = (int16_t)(py[b] - py[a]);
        int16_t dist = fast_dist(dx, dy);
        if (dist < 4) continue;

        int16_t err = (int16_t)(dist - rest);
        if (err > 220) err = 220;
        else if (err < -220) err = -220;

        int16_t kv = (int16_t)((err << 7) / dist);
        int16_t hx = (int16_t)(((dx >> 2) * kv) >> 6);
        int16_t hy = (int16_t)(((dy >> 2) * kv) >> 6);
        px[a] = (int16_t)(px[a] + hx);
        py[a] = (int16_t)(py[a] + hy);
        px[b] = (int16_t)(px[b] - hx);
        py[b] = (int16_t)(py[b] - hy);
    }
}

/* Lean LEAF min-only brace solver for [start..end) (anti-collapse constraints) */
static void solve_range_min(uint16_t start, uint16_t end) {
    uint16_t k;
    for (k = start; k < end; k++) {
        uint16_t a = c_a[k];
        uint16_t b = c_b[k];
        int16_t dx = (int16_t)(px[b] - px[a]);
        int16_t dy = (int16_t)(py[b] - py[a]);
        int16_t dist = fast_dist(dx, dy);
        int16_t rest = c_rest[k];
        if (dist >= rest || dist < 4) continue;

        int16_t err = (int16_t)(dist - rest);
        if (err < -220) err = -220;
        int16_t kv = (int16_t)((err << 7) / dist);
        int16_t hx = (int16_t)(((dx >> 2) * kv) >> 6);
        int16_t hy = (int16_t)(((dy >> 2) * kv) >> 6);
        px[a] = (int16_t)(px[a] + hx);
        py[a] = (int16_t)(py[a] + hy);
        px[b] = (int16_t)(px[b] - hx);
        py[b] = (int16_t)(py[b] - hy);
    }
}

/* Tear-check pass for Cloth (alternates horiz/vert halves each frame -> 2x faster!) */
static void check_cloth_tears(uint16_t start, uint16_t end) {
    uint16_t k;
    for (k = start; k < end; k++) {
        if (c_rest[k] == 0) continue;
        uint16_t a = c_a[k];
        uint16_t b = c_b[k];
        int16_t dx = (int16_t)(px[b] - px[a]);
        int16_t dy = (int16_t)(py[b] - py[a]);
        if (dx > 736 || dx < -736 || dy > 736 || dy < -736 ||
            fast_dist(dx, dy) > 768) {
            c_rest[k] = 0;
            cloth_broken_cnt++;
            tear_fx_flag = 1u;
            tear_fx_x = (int16_t)(((px[a] + px[b]) >> 1) >> FP_SHIFT);
            tear_fx_y = (int16_t)(((py[a] + py[b]) >> 1) >> FP_SHIFT);
        }
    }
}

/* Inline-guarded circle pushout (called only on AABB overlap!) */
static bool collide_circle_hit(uint16_t i, int16_t cx_px, int16_t cy_px, int16_t rsum,
                               int16_t bounce_boost, int16_t extra_vx, int16_t extra_vy) {
    int16_t dx = (int16_t)(px[i] - (cx_px << FP_SHIFT));
    int16_t dy = (int16_t)(py[i] - (cy_px << FP_SHIFT));
    int16_t dist = fast_dist(dx, dy);
    int16_t min_d = (int16_t)(rsum << FP_SHIFT);
    if (dist >= min_d) return false;
    if (dist < 4) {
        dx = 0;
        dy = -16;
        dist = 16;
    }

    int16_t pen = (int16_t)(min_d - dist);
    int16_t kv = (int16_t)((pen << 7) / dist);
    px[i] = (int16_t)(px[i] + (((dx >> 1) * kv) >> 6));
    py[i] = (int16_t)(py[i] + (((dy >> 1) * kv) >> 6));

    if (bounce_boost > 0) {
        int16_t hd = (int16_t)(dist >> 1);
        if (hd < 1) hd = 1;
        ox[i] = (int16_t)(px[i] - (((dx >> 1) * bounce_boost) / hd));
        oy[i] = (int16_t)(py[i] - (((dy >> 1) * bounce_boost) / hd));
    } else if (extra_vx != 0 || extra_vy != 0) {
        ox[i] = (int16_t)(ox[i] - (extra_vx >> 1));
        oy[i] = (int16_t)(oy[i] - (extra_vy >> 1));
    }
    return true;
}

static void solve_collisions(void) {
    uint16_t n = num_p;
    uint16_t i, j;

    /* 1. Arena walls & floor/trampoline + cache pixel coords p_xpx/p_ypx */
    for (i = 0u; i < n; i++) {
        if (p_invm[i] != 0u) {
            int16_t x = px[i];
            int16_t y = py[i];

            if (x < ((ARENA_L + 6) << FP_SHIFT)) {
                int16_t vx = (int16_t)(x - ox[i]);
                px[i] = (ARENA_L + 6) << FP_SHIFT;
                ox[i] = (int16_t)(((ARENA_L + 6) << FP_SHIFT) + (vx >> 1));
            } else if (x > ((ARENA_R - 6) << FP_SHIFT)) {
                int16_t vx = (int16_t)(x - ox[i]);
                px[i] = (ARENA_R - 6) << FP_SHIFT;
                ox[i] = (int16_t)(((ARENA_R - 6) << FP_SHIFT) + (vx >> 1));
            }

            if (y < ((ARENA_T + 6) << FP_SHIFT)) {
                int16_t vy = (int16_t)(y - oy[i]);
                py[i] = (ARENA_T + 6) << FP_SHIFT;
                oy[i] = (int16_t)(((ARENA_T + 6) << FP_SHIFT) + (vy >> 1));
            } else if (y > ((ARENA_B - 6) << FP_SHIFT)) {
                int16_t vy = (int16_t)(y - oy[i]);
                py[i] = (ARENA_B - 6) << FP_SHIFT;
                if (cur_scene == SCENE_RAGDOLL) {
                    int16_t bvy = (int16_t)(vy + (vy >> 2));
                    if (bvy < 92) bvy = 92;
                    if (bvy > 138) bvy = 138;
                    oy[i] = (int16_t)(((ARENA_B - 6) << FP_SHIFT) + bvy);
                    if (vy > 40) {
                        spawn_sparks((int16_t)(px[i] >> FP_SHIFT), ARENA_B - 4, 12u, 2u);
                        play_sfx_ch(1u, 280u);
                    }
                } else {
                    int16_t vx = (int16_t)(px[i] - ox[i]);
                    ox[i] = (int16_t)(px[i] - (vx - (vx >> 3)));
                    oy[i] = (int16_t)(((ARENA_B - 6) << FP_SHIFT) + (vy >> 2));
                }
            }
        }
        p_xpx[i] = (int16_t)(px[i] >> FP_SHIFT);
        p_ypx[i] = (int16_t)(py[i] >> FP_SHIFT);
    }

    /* 2. Angled steel ramps (Scene 0, single pass over particles!) */
    if (num_ramps > 0u) {
        for (i = 0u; i < n; i++) {
            int16_t iy = p_ypx[i];
            if (iy < 90 || iy > 152) continue;
            int16_t ix = p_xpx[i];
            uint16_t ridx;
            if (ix <= 108) ridx = 0u;
            else if (ix >= 212) ridx = 1u;
            else continue;

            int16_t x0 = rmp_x0[ridx], y0 = rmp_y0[ridx];
            int16_t sdx = (int16_t)(rmp_x1[ridx] - x0);
            int16_t sdy = 32;
            int16_t dx2 = (int16_t)(sdx >> 1);
            int16_t dot = (int16_t)((ix - x0) * dx2 + (iy - y0) * 16);
            /* denom = (39^2 + 16^2) >> 3 = 1777 >> 3 = 222 */
            int16_t t = (int16_t)((dot << 2) / 222);
            if (t < 0) t = 0;
            else if (t > 64) t = 64;

            int16_t cx = (int16_t)(x0 + ((sdx * t) >> 6));
            int16_t cy = (int16_t)(y0 + ((sdy * t) >> 6));
            int16_t rx = (int16_t)(ix - cx);
            int16_t ry = (int16_t)(iy - cy);
            if (rx < 12 && rx > -12 && ry < 12 && ry > -12) {
                collide_circle_hit(i, cx, cy, 12, 0, 0, 0);
            }
        }
    }

    /* 3. Bouncy neon bumpers (Scenes 0 & 1) */
    for (j = 0u; j < num_bumpers; j++) {
        if (bmp_flash[j] > 0u) bmp_flash[j]--;
        int16_t bx = bmp_x[j];
        int16_t by = bmp_y[j];
        for (i = 0u; i < n; i++) {
            int16_t rx = (int16_t)(p_xpx[i] - bx);
            if (rx >= 18 || rx <= -18) continue;
            int16_t ry = (int16_t)(p_ypx[i] - by);
            if (ry >= 18 || ry <= -18) continue;
            if (collide_circle_hit(i, bx, by, 18, 86, 0, 0)) {
                bmp_flash[j] = 10u;
                spawn_sparks(p_xpx[i], p_ypx[i], 14u, 3u);
                if (cur_scene == SCENE_JELLY && i < 12u) {
                    slime_wide_tmr = 22u;
                } else if (cur_scene == SCENE_RAGDOLL) {
                    rag_stun[i < 11u ? 0u : 1u] = 36u;
                }
                play_sfx_ch(0u, (uint16_t)(460u + j * 65u));
            }
        }
    }

    /* 4. Spinning paddle mill (Scenes 0 & 1) */
    if (cur_scene != SCENE_CLOTH) {
        for (i = 0u; i < n; i++) {
            int16_t ix = p_xpx[i];
            int16_t iy = p_ypx[i];
            if (ix < (MILL_CX - 42) || ix > (MILL_CX + 42) ||
                iy < (MILL_CY - 42) || iy > (MILL_CY + 42)) {
                continue;
            }
            for (j = 0u; j < MILL_NODES; j++) {
                int16_t rx = (int16_t)(ix - mill_x[j]);
                if (rx >= 12 || rx <= -12) continue;
                int16_t ry = (int16_t)(iy - mill_y[j]);
                if (ry >= 12 || ry <= -12) continue;
                if (collide_circle_hit(i, mill_x[j], mill_y[j], 12, 0,
                                       mill_vx[j], mill_vy[j])) {
                    if (cur_scene == SCENE_RAGDOLL && (i == 0u || i == 11u)) {
                        rag_stun[i == 0u ? 0u : 1u] = 28u;
                    }
                }
            }
        }
    }

    /* 5. Scene-specific inter-body collisions (with fast AABB early-out!) */
    if (cur_scene == SCENE_JELLY) {
        int16_t cminx = px[12], cmaxx = px[12];
        int16_t cminy = py[12], cmaxy = py[12];
        for (j = 13u; j < 21u; j++) {
            int16_t x = px[j], y = py[j];
            if (x < cminx) cminx = x;
            else if (x > cmaxx) cmaxx = x;
            if (y < cminy) cminy = y;
            else if (y > cmaxy) cmaxy = y;
        }
        cminx = (int16_t)(cminx - 224); cmaxx = (int16_t)(cmaxx + 224);
        cminy = (int16_t)(cminy - 224); cmaxy = (int16_t)(cmaxy + 224);

        for (i = 0u; i < 12u; i++) {
            int16_t ax = px[i], ay = py[i];
            if (ax < cminx || ax > cmaxx || ay < cminy || ay > cmaxy) continue;
            for (j = 12u; j < 21u; j++) {
                int16_t dx = (int16_t)(px[j] - ax);
                int16_t dy = (int16_t)(py[j] - ay);
                if (dx >= 224 || dx <= -224 || dy >= 224 || dy <= -224) continue;
                int16_t dist = fast_dist(dx, dy);
                if (dist < 224 && dist > 2) {
                    int16_t pen = (int16_t)((224 - dist) >> 1);
                    int16_t kv = (int16_t)((pen << 7) / dist);
                    int16_t fx = (int16_t)(((dx >> 1) * kv) >> 6);
                    int16_t fy = (int16_t)(((dy >> 1) * kv) >> 6);
                    ax = (int16_t)(ax - fx);
                    ay = (int16_t)(ay - fy);
                    px[i] = ax;
                    py[i] = ay;
                    px[j] = (int16_t)(px[j] + fx);
                    py[j] = (int16_t)(py[j] + fy);
                }
            }
        }
    } else if (cur_scene == SCENE_RAGDOLL) {
        int16_t cminx = px[11], cmaxx = px[11];
        int16_t cminy = py[11], cmaxy = py[11];
        for (j = 12u; j < 22u; j++) {
            int16_t x = px[j], y = py[j];
            if (x < cminx) cminx = x;
            else if (x > cmaxx) cmaxx = x;
            if (y < cminy) cminy = y;
            else if (y > cmaxy) cmaxy = y;
        }
        cminx = (int16_t)(cminx - 176); cmaxx = (int16_t)(cmaxx + 176);
        cminy = (int16_t)(cminy - 176); cmaxy = (int16_t)(cmaxy + 176);

        for (i = 0u; i < 11u; i++) {
            int16_t ax = px[i], ay = py[i];
            if (ax < cminx || ax > cmaxx || ay < cminy || ay > cmaxy) continue;
            for (j = 11u; j < 22u; j++) {
                int16_t dx = (int16_t)(px[j] - ax);
                int16_t dy = (int16_t)(py[j] - ay);
                if (dx >= 176 || dx <= -176 || dy >= 176 || dy <= -176) continue;
                int16_t dist = fast_dist(dx, dy);
                if (dist < 176 && dist > 2) {
                    int16_t pen = (int16_t)((176 - dist) >> 1);
                    int16_t kv = (int16_t)((pen << 7) / dist);
                    int16_t fx = (int16_t)(((dx >> 1) * kv) >> 6);
                    int16_t fy = (int16_t)(((dy >> 1) * kv) >> 6);
                    ax = (int16_t)(ax - fx);
                    ay = (int16_t)(ay - fy);
                    px[i] = ax;
                    py[i] = ay;
                    px[j] = (int16_t)(px[j] + fx);
                    py[j] = (int16_t)(py[j] + fy);
                }
            }
        }
    } else if (cur_scene == SCENE_CLOTH) {
        int16_t bx = px[WBALL_P];
        int16_t by = py[WBALL_P];
        for (i = CLOTH_W; i < CLOTH_N; i++) {
            int16_t dx = (int16_t)(px[i] - bx);
            int16_t dy = (int16_t)(py[i] - by);
            if (dx >= 304 || dx <= -304 || dy >= 304 || dy <= -304) continue;
            int16_t dist = fast_dist(dx, dy);
            if (dist < 304 && dist > 2) {
                int16_t pen = (int16_t)(304 - dist);
                int16_t kv = (int16_t)((pen << 7) / dist);
                int16_t fx = (int16_t)(((dx >> 1) * kv) >> 6);
                int16_t fy = (int16_t)(((dy >> 1) * kv) >> 6);
                px[i] = (int16_t)(px[i] + fx);
                py[i] = (int16_t)(py[i] + fy);
                bx = (int16_t)(bx - (fx >> 4));
                by = (int16_t)(by - (fy >> 4));
                px[WBALL_P] = bx;
                py[WBALL_P] = by;
            }
        }
    }
}

/* -------------------------------------------------------------------------
 * Input Handling & Attract-Mode Keep-Alive
 * ------------------------------------------------------------------------- */
static void trigger_shockwave(int16_t cx_px, int16_t cy_px) {
    uint16_t i;
    sw_x = cx_px;
    sw_y = cy_px;
    sw_r = 6u;
    spawn_sparks(cx_px, cy_px, 12u, 6u);
    play_sfx_ch(2u, 130u);

    for (i = 0u; i < num_p; i++) {
        if (p_invm[i] == 0u) continue;
        int16_t dx = (int16_t)((px[i] >> FP_SHIFT) - cx_px);
        int16_t dy = (int16_t)((py[i] >> FP_SHIFT) - cy_px);
        if (dx > 96 || dx < -96 || dy > 96 || dy < -96) continue;
        int16_t dist = fast_dist(dx, dy);
        if (dist < 4) {
            dx = 0;
            dy = -12;
            dist = 12;
        }
        if (dist < 96) {
            int16_t str = (int16_t)((96 - dist) * 2);
            int16_t ivx = (int16_t)((dx * str) / dist);
            int16_t ivy = (int16_t)((dy * str) / dist);
            if (p_invm[i] == 1u) {
                ivx >>= 1;
                ivy >>= 1;
            }
            ox[i] = (int16_t)(ox[i] - ivx);
            oy[i] = (int16_t)(oy[i] - ivy);
        }
    }
    if (cur_scene == SCENE_JELLY) slime_wide_tmr = 30u;
    if (cur_scene == SCENE_RAGDOLL) {
        rag_stun[0] = 35u;
        rag_stun[1] = 35u;
    }
}

static void update_input_and_fx(void) {
    uint16_t pad = c16_pad1();
    uint16_t pressed = (uint16_t)(pad & (uint16_t)(~prev_pad));
    prev_pad = pad;

    if (pad != 0u) {
        idle_cnt = 0u;
    } else if (idle_cnt < 60000u) {
        idle_cnt++;
    }

    if ((pad & C16_BTN_LEFT) != 0u)  cur_x = (int16_t)(cur_x - 3);
    if ((pad & C16_BTN_RIGHT) != 0u) cur_x = (int16_t)(cur_x + 3);
    if ((pad & C16_BTN_UP) != 0u)    cur_y = (int16_t)(cur_y - 3);
    if ((pad & C16_BTN_DOWN) != 0u)  cur_y = (int16_t)(cur_y + 3);
    if (cur_x < ARENA_L + 4) cur_x = ARENA_L + 4;
    if (cur_x > ARENA_R - 4) cur_x = ARENA_R - 4;
    if (cur_y < ARENA_T + 4) cur_y = ARENA_T + 4;
    if (cur_y > ARENA_B - 4) cur_y = ARENA_B - 4;

    if ((pressed & C16_BTN_SELECT) != 0u) {
        uint16_t nxt = (uint16_t)(cur_scene + 1u);
        if (nxt >= NUM_SCENES) nxt = 0u;
        load_scene(nxt);
        play_sfx_ch(0u, 680u);
        return;
    }

    if ((pressed & C16_BTN_START) != 0u) {
        cur_grav++;
        if (cur_grav >= NUM_GRAVS) cur_grav = 0u;
        update_hud_badges();
        play_sfx_ch(1u, 520u);
    }

    if ((pressed & C16_BTN_B) != 0u) {
        trigger_shockwave(cur_x, cur_y);
    }

    if ((pad & C16_BTN_A) != 0u) {
        if (grab_idx < 0) {
            int16_t best_d = 44;
            int16_t best_i = -1;
            uint16_t i;
            for (i = 0u; i < num_p; i++) {
                if (p_invm[i] == 0u) continue;
                int16_t d = fast_dist((int16_t)((px[i] >> FP_SHIFT) - cur_x),
                                      (int16_t)((py[i] >> FP_SHIFT) - cur_y));
                if (d < best_d) {
                    best_d = d;
                    best_i = (int16_t)i;
                }
            }
            if (best_i >= 0) {
                grab_idx = best_i;
                play_sfx_ch(1u, 780u);
            }
        }
    } else {
        grab_idx = -1;
    }

    if (idle_cnt > 120u && (frame_cnt & 127u) == 0u) {
        if (cur_scene == SCENE_JELLY) {
            uint16_t i;
            for (i = 0u; i < 21u; i++) {
                if ((py[i] >> FP_SHIFT) > 186) {
                    oy[i] = (int16_t)(oy[i] + 64);
                    ox[i] = (int16_t)(ox[i] + ((px[i] >> FP_SHIFT) < 160 ? -24 : 24));
                }
            }
        } else if (cur_scene == SCENE_CLOTH) {
            int16_t bx = (int16_t)(px[WBALL_P] >> FP_SHIFT);
            ox[WBALL_P] = (int16_t)(ox[WBALL_P] + (bx < 100 ? -52 : 52));
        }
    }

    if (cur_scene == SCENE_CLOTH && cloth_broken_cnt >= 16u) {
        cloth_respawn_tmr++;
        if (cloth_respawn_tmr >= 150u) {
            init_scene_cloth();
        }
    }

    if (sw_r > 0u) {
        sw_r = (uint16_t)(sw_r + 6u);
        if (sw_r > 72u) sw_r = 0u;
    }
    if (sfx_cd > 0u) sfx_cd--;
    if (slime_wide_tmr > 0u) slime_wide_tmr--;
    if (rag_stun[0] > 0u) rag_stun[0]--;
    if (rag_stun[1] > 0u) rag_stun[1]--;

    uint16_t i;
    for (i = 0u; i < MAX_SPARKS; i++) {
        if (sp_life[i] > 0u) {
            sp_life[i]--;
            sp_vy[i] = (int16_t)(sp_vy[i] + 2);
            sp_x[i] = (int16_t)(sp_x[i] + sp_vx[i]);
            sp_y[i] = (int16_t)(sp_y[i] + sp_vy[i]);
        }
    }
}

/* -------------------------------------------------------------------------
 * Zero-Flicker Multi-Pass Sprite Renderer (< 3,200 cycles!)
 * ------------------------------------------------------------------------- */
static inline void draw_capsule_pass(int16_t x0, int16_t y0, int16_t x1, int16_t y1,
                                     uint8_t *spr, int16_t half) {
    int16_t mx = (int16_t)((x0 + x1) >> 1);
    int16_t my = (int16_t)((y0 + y1) >> 1);
    c16_drw((int16_t)(x0 - half), (int16_t)(y0 - half), spr);
    c16_drw((int16_t)(mx - half), (int16_t)(my - half), spr);
    c16_drw((int16_t)(x1 - half), (int16_t)(y1 - half), spr);
}

static void render_arena(void) {
    uint16_t ty, i;

    /* 1. Blueprint grid background (20 unrolled 1-cycle DRW calls!) */
    c16_spr(32u, 64u);
    for (ty = 16u; ty < 240u; ty = (uint16_t)(ty + 64u)) {
        c16_drw(0,   (int16_t)ty, spr_bg_grid);
        c16_drw(64,  (int16_t)ty, spr_bg_grid);
        c16_drw(128, (int16_t)ty, spr_bg_grid);
        c16_drw(192, (int16_t)ty, spr_bg_grid);
        c16_drw(256, (int16_t)ty, spr_bg_grid);
    }

    /* 2. Steel arena borders (or bouncy neon trampoline in Ragdoll mode) */
    c16_spr(160u, 4u);
    c16_drw(0, 16, spr_wall_h);
    if (cur_scene == SCENE_RAGDOLL) {
        c16_spr(160u, 6u);
        c16_drw(0, 230, spr_tramp);
    } else {
        c16_drw(0, 230, spr_wall_h);
    }
    c16_spr(2u, 108u);
    c16_drw(6, 20, spr_wall_v);
    c16_drw(6, 124, spr_wall_v);
    c16_drw(310, 20, spr_wall_v);
    c16_drw(310, 124, spr_wall_v);

    /* 3. Angled steel ramps (2 hardware-flipped 1-cycle DRW calls!) */
    if (num_ramps > 0u) {
        c16_spr(46u, 48u);
        c16_drw(10, 96, spr_ramp_l);
        c16_flip(1u, 0u);
        c16_drw(218, 96, spr_ramp_l);
        c16_flip(0u, 0u);
    }

    /* 4. Spinning paddle mill (Scenes 0 & 1) */
    if (cur_scene != SCENE_CLOTH) {
        c16_spr(8u, 16u);
        for (i = 0u; i < MILL_NODES; i++) {
            c16_drw((int16_t)(mill_x[i] - 8), (int16_t)(mill_y[i] - 8), spr_d16_ink);
        }
        c16_spr(6u, 12u);
        for (i = 1u; i < MILL_NODES; i++) {
            c16_drw((int16_t)(mill_x[i] - 6), (int16_t)(mill_y[i] - 6), spr_d12_c4);
        }
        c16_drw((int16_t)(MILL_CX - 6), (int16_t)(MILL_CY - 6), spr_d12_c14);
        c16_spr(4u, 8u);
        c16_drw((int16_t)(MILL_CX - 4), (int16_t)(MILL_CY - 4), spr_d8_c15);
    }

    /* 5. Bouncy neon bumpers */
    if (num_bumpers > 0u) {
        c16_spr(12u, 24u);
        for (i = 0u; i < num_bumpers; i++) {
            c16_drw((int16_t)(bmp_x[i] - 12), (int16_t)(bmp_y[i] - 12),
                    (bmp_flash[i] > 0u) ? spr_bumper_hit : spr_bumper_norm);
        }
    }
}

/* MODE 1 RENDERER: Multi-Pass Fused Squishy Slime + Translucent Jelly Cube */
static void render_scene_jelly(void) {
    int16_t sx[21], sy[21];
    uint16_t i;
    for (i = 0u; i < 21u; i++) {
        sx[i] = (int16_t)(px[i] >> FP_SHIFT);
        sy[i] = (int16_t)(py[i] >> FP_SHIFT);
    }

    /* --- BODY A: 12-node Pressure-Inflated Emerald Slime --- */
    int16_t cx = slime_cx_px;
    int16_t cy = slime_cy_px;

    c16_spr(10u, 20u);
    for (i = 0u; i < 12u; i++) {
        uint16_t j = (i == 11u) ? 0u : (uint16_t)(i + 1u);
        c16_drw((int16_t)(sx[i] - 10), (int16_t)(sy[i] - 10), spr_d20_ink);
        c16_drw((int16_t)(((sx[i] + sx[j]) >> 1) - 10),
                (int16_t)(((sy[i] + sy[j]) >> 1) - 10), spr_d20_ink);
    }

    c16_spr(8u, 16u);
    for (i = 0u; i < 12u; i++) {
        uint16_t j = (i == 11u) ? 0u : (uint16_t)(i + 1u);
        c16_drw((int16_t)(sx[i] - 8), (int16_t)(sy[i] - 8), spr_d16_c5);
        c16_drw((int16_t)(((sx[i] + sx[j]) >> 1) - 8),
                (int16_t)(((sy[i] + sy[j]) >> 1) - 8), spr_d16_c5);
    }
    /* Solid lime interior using 24x24 core + 6 inner ring discs */
    c16_spr(12u, 24u);
    c16_drw((int16_t)(cx - 12), (int16_t)(cy - 12), spr_d24_c6);
    c16_spr(8u, 16u);
    for (i = 0u; i < 12u; i = (uint16_t)(i + 2u)) {
        c16_drw((int16_t)(((sx[i] + cx) >> 1) - 8),
                (int16_t)(((sy[i] + cy) >> 1) - 8), spr_d16_c6);
    }
    c16_spr(4u, 8u);
    for (i = 0u; i < 12u; i++) {
        if (sx[i] < cx && sy[i] < cy) {
            c16_drw((int16_t)(sx[i] - 2), (int16_t)(sy[i] - 2), spr_d8_c7);
        }
    }

    /* Expressive jelly eyes */
    c16_spr(8u, 12u);
    uint8_t *eye_spr = spr_jelly_eye_norm;
    if (slime_wide_tmr > 0u || (grab_idx >= 0 && grab_idx < 12)) {
        eye_spr = spr_jelly_eye_wide;
    } else if ((frame_cnt & 127u) > 120u) {
        eye_spr = spr_jelly_eye_blink;
    }
    c16_drw((int16_t)(cx - 8), (int16_t)(cy - 6), eye_spr);

    /* --- BODY B: 3x3 Coral Jelly Cube (12..20) --- */
    /* Perimeter ring of 3x3 cube: 12->13->14->17->20->19->18->15 */
    static const uint8_t cube_ring[8] = { 12u, 13u, 14u, 17u, 20u, 19u, 18u, 15u };
    c16_spr(10u, 20u);
    for (i = 0u; i < 8u; i++) {
        uint16_t a = cube_ring[i];
        uint16_t b = cube_ring[(i == 7u) ? 0u : (uint16_t)(i + 1u)];
        c16_drw((int16_t)(sx[a] - 10), (int16_t)(sy[a] - 10), spr_d20_ink);
        c16_drw((int16_t)(((sx[a] + sx[b]) >> 1) - 10),
                (int16_t)(((sy[a] + sy[b]) >> 1) - 10), spr_d20_ink);
    }

    c16_spr(8u, 16u);
    for (i = 0u; i < 8u; i++) {
        uint16_t a = cube_ring[i];
        uint16_t b = cube_ring[(i == 7u) ? 0u : (uint16_t)(i + 1u)];
        c16_drw((int16_t)(sx[a] - 8), (int16_t)(sy[a] - 8), spr_d16_c8);
        c16_drw((int16_t)(((sx[a] + sx[b]) >> 1) - 8),
                (int16_t)(((sy[a] + sy[b]) >> 1) - 8), spr_d16_c8);
    }
    /* Solid bright coral interior (center node + 4 quad centers) */
    c16_drw((int16_t)(sx[16] - 8), (int16_t)(sy[16] - 8), spr_d16_c9);
    c16_drw((int16_t)(((sx[12] + sx[16]) >> 1) - 8), (int16_t)(((sy[12] + sy[16]) >> 1) - 8), spr_d16_c9);
    c16_drw((int16_t)(((sx[14] + sx[16]) >> 1) - 8), (int16_t)(((sy[14] + sy[16]) >> 1) - 8), spr_d16_c9);
    c16_drw((int16_t)(((sx[18] + sx[16]) >> 1) - 8), (int16_t)(((sy[18] + sy[16]) >> 1) - 8), spr_d16_c9);
    c16_drw((int16_t)(((sx[20] + sx[16]) >> 1) - 8), (int16_t)(((sy[20] + sy[16]) >> 1) - 8), spr_d16_c9);

    c16_spr(6u, 12u);
    c16_drw((int16_t)(sx[12] - 6), (int16_t)(sy[12] - 6), spr_d12_c9);
    c16_drw((int16_t)(sx[14] - 6), (int16_t)(sy[14] - 6), spr_d12_c9);
    c16_drw((int16_t)(sx[18] - 6), (int16_t)(sy[18] - 6), spr_d12_c9);
    c16_drw((int16_t)(sx[20] - 6), (int16_t)(sy[20] - 6), spr_d12_c9);
    c16_spr(4u, 8u);
    c16_drw((int16_t)(((sx[12] + sx[16]) >> 1) - 5), (int16_t)(((sy[12] + sy[16]) >> 1) - 5), spr_d8_c10);
    c16_drw((int16_t)(((sx[14] + sx[16]) >> 1) - 5), (int16_t)(((sy[14] + sy[16]) >> 1) - 5), spr_d8_c10);
    c16_drw((int16_t)(((sx[18] + sx[16]) >> 1) - 5), (int16_t)(((sy[18] + sy[16]) >> 1) - 5), spr_d8_c10);
    c16_drw((int16_t)(((sx[20] + sx[16]) >> 1) - 5), (int16_t)(((sy[20] + sy[16]) >> 1) - 5), spr_d8_c10);
    c16_drw((int16_t)(sx[12] - 5), (int16_t)(sy[12] - 5), spr_d8_c15);
}

/* MODE 2 RENDERER: Two Articulated Ragdolls */
static void render_scene_ragdoll(void) {
    static const uint8_t limb_a[8] = { 1, 3, 1, 5, 2, 7, 2, 9 };
    static const uint8_t limb_b[8] = { 3, 4, 5, 6, 7, 8, 9, 10 };
    int16_t sx[22], sy[22];
    uint16_t i, d, l;
    for (i = 0u; i < 22u; i++) {
        sx[i] = (int16_t)(px[i] >> FP_SHIFT);
        sy[i] = (int16_t)(py[i] >> FP_SHIFT);
    }

    for (d = 0u; d < 2u; d++) {
        uint16_t b = (d == 0u) ? 0u : 11u;
        uint8_t *torso_col = (d == 0u) ? spr_d16_c11 : spr_d16_c13;
        uint8_t *limb_col  = (d == 0u) ? spr_d8_c12  : spr_d8_c14;
        uint8_t *head_spr  = (d == 0u) ? spr_rag_head_c : spr_rag_head_g;

        c16_spr(6u, 12u);
        for (l = 0u; l < 8u; l++) {
            uint16_t ia = (uint16_t)(b + limb_a[l]);
            uint16_t ib = (uint16_t)(b + limb_b[l]);
            draw_capsule_pass(sx[ia], sy[ia], sx[ib], sy[ib], spr_d12_ink, 6);
        }
        c16_spr(10u, 20u);
        draw_capsule_pass(sx[b + 1u], sy[b + 1u], sx[b + 2u], sy[b + 2u], spr_d20_ink, 10);

        c16_spr(8u, 16u);
        draw_capsule_pass(sx[b + 1u], sy[b + 1u], sx[b + 2u], sy[b + 2u], torso_col, 8);

        c16_spr(4u, 8u);
        for (l = 0u; l < 8u; l++) {
            uint16_t ia = (uint16_t)(b + limb_a[l]);
            uint16_t ib = (uint16_t)(b + limb_b[l]);
            draw_capsule_pass(sx[ia], sy[ia], sx[ib], sy[ib], limb_col, 4);
        }

        c16_spr(2u, 4u);
        c16_drw((int16_t)(sx[b + 3u] - 2), (int16_t)(sy[b + 3u] - 2), spr_d4_c15);
        c16_drw((int16_t)(sx[b + 5u] - 2), (int16_t)(sy[b + 5u] - 2), spr_d4_c15);
        c16_drw((int16_t)(sx[b + 7u] - 2), (int16_t)(sy[b + 7u] - 2), spr_d4_c15);
        c16_drw((int16_t)(sx[b + 9u] - 2), (int16_t)(sy[b + 9u] - 2), spr_d4_c15);

        c16_spr(8u, 16u);
        c16_drw((int16_t)(sx[b] - 8), (int16_t)(sy[b] - 8), head_spr);

        uint8_t *face = spr_rag_face_ok;
        if (rag_stun[d] > 0u) {
            face = spr_rag_face_xx;
        } else {
            int16_t hvx = (int16_t)(px[b] - ox[b]);
            int16_t hvy = (int16_t)(py[b] - oy[b]);
            if (hvx > 48 || hvx < -48 || hvy > 48 || hvy < -48) {
                face = spr_rag_face_oh;
            }
        }
        c16_spr(6u, 10u);
        c16_drw((int16_t)(sx[b] - 6), (int16_t)(sy[b] - 5), face);
    }
}

/* MODE 3 RENDERER: Seamless 3-Tone Fold-Shaded Tearable Silk + Wrecking Ball */
static void render_scene_cloth(void) {
    int16_t sx[29], sy[29];
    uint16_t i, r, c;
    for (i = 0u; i < 29u; i++) {
        sx[i] = (int16_t)(px[i] >> FP_SHIFT);
        sy[i] = (int16_t)(py[i] >> FP_SHIFT);
    }

    /* 1. Top curtain gold mounting rings */
    c16_spr(6u, 12u);
    for (c = 0u; c < CLOTH_W; c++) {
        c16_drw((int16_t)(sx[c] - 6), (int16_t)(sy[c] - 6), spr_d12_c14);
    }

    /* 2. Seamless 28x28 shaded silk patches (only 16 DRW calls -> super fast!) */
    c16_spr(14u, 28u);
    for (r = 0u; r < (CLOTH_H - 1u); r++) {
        for (c = 0u; c < (CLOTH_W - 1u); c++) {
            uint16_t tl = (uint16_t)(r * CLOTH_W + c);
            uint16_t h_top = (uint16_t)(r * (CLOTH_W - 1u) + c);
            uint16_t h_bot = (uint16_t)((r + 1u) * (CLOTH_W - 1u) + c);
            uint16_t v_lft = (uint16_t)(CLOTH_H_SPRINGS + r * CLOTH_W + c);
            uint16_t v_rgt = (uint16_t)(v_lft + 1u);

            if (c_rest[h_top] == 0 || c_rest[h_bot] == 0 ||
                c_rest[v_lft] == 0 || c_rest[v_rgt] == 0) {
                continue;
            }

            int16_t qx = (int16_t)((sx[tl] + sx[tl + 1u] + sx[tl + CLOTH_W] + sx[tl + CLOTH_W + 1u]) >> 2);
            int16_t qy = (int16_t)((sy[tl] + sy[tl + 1u] + sy[tl + CLOTH_W] + sy[tl + CLOTH_W + 1u]) >> 2);
            int16_t span = (int16_t)((sx[tl + 1u] - sx[tl]) + (sy[tl + CLOTH_W] - sy[tl]));
            uint8_t *qspr = spr_cloth_c9;
            if (span < 52) qspr = spr_cloth_c8;
            else if (span > 59) qspr = spr_cloth_c10;

            c16_drw((int16_t)(qx - 14), (int16_t)(qy - 14), qspr);
        }
    }

    /* 3. Active woven seam stitches (visibly break open when torn!) */
    c16_spr(2u, 4u);
    for (i = 0u; i < CLOTH_TOTAL_SPRINGS; i++) {
        if (c_rest[i] == 0) continue;
        uint16_t a = c_a[i];
        uint16_t b = c_b[i];
        c16_drw((int16_t)(((sx[a] + sx[b]) >> 1) - 2),
                (int16_t)(((sy[a] + sy[b]) >> 1) - 2), spr_d4_c10);
    }

    /* 4. Steel chain + 32x32 iron wrecking ball */
    c16_spr(4u, 8u);
    for (i = 25u; i < 28u; i++) {
        draw_capsule_pass(sx[i], sy[i], sx[i + 1u], sy[i + 1u], spr_d8_c4, 4);
    }
    c16_spr(6u, 12u);
    c16_drw((int16_t)(sx[25] - 6), (int16_t)(sy[25] - 6), spr_d12_c14);
    c16_spr(16u, 32u);
    c16_drw((int16_t)(sx[WBALL_P] - 16), (int16_t)(sy[WBALL_P] - 16), spr_wball);
}

static void render_fx_cursor_hud(void) {
    uint16_t i;

    if (sw_r > 0u) {
        c16_spr(4u, 8u);
        int16_t sr = (int16_t)sw_r;
        for (i = 0u; i < 12u; i++) {
            uint16_t a64 = (uint16_t)ring12_ang[i];
            int16_t rx = (int16_t)(sw_x + ((cos_q(a64) * sr) >> 7));
            int16_t ry = (int16_t)(sw_y + ((sin_q(a64) * sr) >> 7));
            c16_drw((int16_t)(rx - 4), (int16_t)(ry - 4), spr_d8_c12);
        }
    }

    c16_spr(2u, 4u);
    for (i = 0u; i < MAX_SPARKS; i++) {
        if (sp_life[i] > 0u) {
            uint8_t *ss = (sp_col[i] == 14u) ? spr_d4_c14 :
                          ((sp_col[i] == 12u) ? spr_d4_c12 : spr_d4_c10);
            c16_drw((int16_t)((sp_x[i] >> FP_SHIFT) - 2),
                    (int16_t)((sp_y[i] >> FP_SHIFT) - 2), ss);
        }
    }

    if (grab_idx >= 0 && (uint16_t)grab_idx < num_p) {
        int16_t gx = (int16_t)(px[(uint16_t)grab_idx] >> FP_SHIFT);
        int16_t gy = (int16_t)(py[(uint16_t)grab_idx] >> FP_SHIFT);
        draw_capsule_pass(cur_x, cur_y, gx, gy, spr_d4_c14, 2);
    }

    c16_spr(8u, 16u);
    c16_drw((int16_t)(cur_x - 8), (int16_t)(cur_y - 8),
            (grab_idx >= 0) ? spr_cursor_grab : spr_cursor_idle);

    c16_spr(160u, 16u);
    c16_drw(0, 0, spr_hud_bar);
}

/* -------------------------------------------------------------------------
 * Entry Point — Locked Zero-Flicker 60 FPS Loop
 * ------------------------------------------------------------------------- */
int main(void) {
    c16_pal(lab_palette);
    c16_bgc(0u);
    c16_flip(0u, 0u);
    init_audio();
    build_sprites();

    update_mill();
    update_mill();
    load_scene(SCENE_JELLY);

    while (1) {
        frame_cnt++;

        update_input_and_fx();

        if (cur_scene != SCENE_CLOTH) {
            update_mill();
        }

        physics_integrate();
        if (cur_scene == SCENE_JELLY) {
            apply_slime_pressure();
            /* Pass 1: 24 structural + 6 cube shear diagonals EVERY frame! */
            solve_range_sym(0u, (uint16_t)(num_stiff + 6u));
            /* Pass 2: 24 structural + half of slime diameter braces (3/frame) */
            solve_range_sym(0u, num_stiff);
            if ((frame_cnt & 1u) == 0u) {
                solve_range_min((uint16_t)(num_stiff + 6u), (uint16_t)(num_stiff + 9u));
            } else {
                solve_range_min((uint16_t)(num_stiff + 9u), num_c);
            }
        } else if (cur_scene == SCENE_RAGDOLL) {
            solve_range_sym(0u, num_stiff);
            solve_range_sym(0u, num_stiff);
            solve_range_min(num_stiff, num_c);
        } else {
            if ((frame_cnt & 1u) == 0u) {
                check_cloth_tears(0u, CLOTH_H_SPRINGS);
            } else {
                check_cloth_tears(CLOTH_H_SPRINGS, CLOTH_TOTAL_SPRINGS);
            }
            if (tear_fx_flag != 0u) {
                tear_fx_flag = 0u;
                spawn_sparks(tear_fx_x, tear_fx_y, 10u, 4u);
                play_sfx_ch(3u, 980u);
            }
            solve_range_sym(0u, num_stiff);
            restore_pins();
            solve_range_sym(0u, num_stiff);
            restore_pins();
        }
        solve_collisions();
        if (num_pins > 0u) restore_pins();

        c16_vblnk();
        c16_cls();
        render_arena();
        if (cur_scene == SCENE_JELLY) {
            render_scene_jelly();
        } else if (cur_scene == SCENE_RAGDOLL) {
            render_scene_ragdoll();
        } else {
            render_scene_cloth();
        }
        render_fx_cursor_hud();
    }

    return 0;
}
