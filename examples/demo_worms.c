/*
 * WORMS-QT16 — Fully Destructible Convex/Overhanging Terrain Demo for Chip16
 * Written in C99 and compiled with cc16 (-O2).
 *
 * Architecture:
 *   - Non-heightmap 320x192 destructible terrain (y = 24..215) backed by a
 *     5x3 forest of 64x64 Quadtrees (levels: 64x64 -> 32x32 -> 16x16 -> 8x8):
 *       * QT_EMPTY : 0 bytes, 0 DRW calls, O(1) collision skip.
 *       * QT_SOLID : 0 dynamic bytes, fast DRW using seamless tiled soil
 *                    textures (32x32, 16x16, 8x8), O(1) collision hit.
 *       * QT_MIXED : Subdivided to 8x8 pixel-exact 4bpp mutable sprite leaves
 *                    (32 bytes each, pooled in heap RAM) for grass crusts,
 *                    natural stone arches, overhangs, caves, floating islands,
 *                    and circular blast craters with charred scorch rings.
 *   - Dynamic Quadtree Splitting & Coarsening:
 *       * Explosions recursively intersect the quadtree, pruning untouched
 *         subtrees, wiping fully enclosed nodes in O(1), splitting solid
 *         blocks on demand into 8x8 leaves along the crater rim, carving
 *         pixel-exact circular craters + 2-tone scorch rings, and collapsing
 *         emptied subtrees back up into QT_EMPTY nodes.
 *   - Cached Quadtree Draw Lists:
 *       * Whenever the quadtree mutates, a compact flat draw list is rebuilt
 *         grouped by node size (64, 32, 16, 8), rendering the entire 320x192
 *         destructible landscape at a locked 60 FPS with zero flicker.
 *   - Live Quadtree Debug Overlay (Select):
 *       * Color-coded wireframes (64x64 yellow, 32x32 orange, 16x16 cyan,
 *         8x8 white) visualize real-time splitting and merging as you blast!
 *
 * Controls (Pad 1):
 *   D-Pad  : Move launch point freely (MOVE mode) / Rotate aim angle (AIM mode)
 *   A      : Lock launch point & select direction (MOVE -> AIM), then FIRE!
 *   B      : Cancel aiming (AIM -> MOVE) / Cycle weapon (BAZ / CLST / MEGA)
 *   Select : Toggle live Quadtree subdivision overlay
 *   Start  : Cycle / regenerate non-heightmap map (ARCH / FORT / RING)
 */

#include <chip16.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/* -------------------------------------------------------------------------
 * Palette (Chip16 v2.0 canonical RGB byte order: R, G, B)
 * ------------------------------------------------------------------------- */
static const uint8_t game_palette[48] = {
    /*  0: Sky Zenith (#2C7AD6)     */ 0x2C, 0x7A, 0xD6,
    /*  1: Charcoal Scorch (#18141E)*/ 0x18, 0x14, 0x1E,
    /*  2: Dark Rock (#3E4054)      */ 0x3E, 0x40, 0x54,
    /*  3: Mid Stone (#5D6178)      */ 0x5D, 0x61, 0x78,
    /*  4: Dark Earth (#5C341E)     */ 0x5C, 0x34, 0x1E,
    /*  5: Rich Soil (#8C532B)      */ 0x8C, 0x53, 0x2B,
    /*  6: Warm Ochre (#BA773E)     */ 0xBA, 0x77, 0x3E,
    /*  7: Deep Grass (#2A8234)     */ 0x2A, 0x82, 0x34,
    /*  8: Lush Grass (#5CE046)     */ 0x5C, 0xE0, 0x46,
    /*  9: Horizon Mist (#78BEFA)   */ 0x78, 0xBE, 0xFA,
    /* 10: Deep Water/Mtn (#1E5CA8) */ 0x1E, 0x5C, 0xA8,
    /* 11: Wave Cyan (#2CB4E8)      */ 0x2C, 0xB4, 0xE8,
    /* 12: Blast Red (#E83B2E)      */ 0xE8, 0x3B, 0x2E,
    /* 13: Fire Orange (#FF8C24)    */ 0xFF, 0x8C, 0x24,
    /* 14: Bright Yellow (#FFE84A)  */ 0xFF, 0xE8, 0x4A,
    /* 15: Pure White (#FFFFFF)     */ 0xFF, 0xFF, 0xFF,
};

/* -------------------------------------------------------------------------
 * Compact Trig LUT (256-entry int8_t sine; cos(a) = sin(a + 64))
 * ------------------------------------------------------------------------- */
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

static int8_t sin256[256];

static int16_t sin_a(uint8_t a) { return (int16_t)sin256[a]; }
static int16_t cos_a(uint8_t a) { return (int16_t)sin256[(uint8_t)(a + 64u)]; }

static void init_trig(void) {
    uint16_t i;
    for (i = 0; i < 256u; i++) {
        uint16_t idx = i >> 2;
        int16_t frac = (int16_t)(i & 3u);
        int16_t s0 = (int16_t)sin64[idx & 63u];
        int16_t s1 = (int16_t)sin64[(idx + 1u) & 63u];
        sin256[i] = (int8_t)(s0 + (((s1 - s0) * frac) >> 2));
    }
}

/* -------------------------------------------------------------------------
 * Seamless 8x8 Soil Texture (aligned across 64/32/16/8 quadtree levels!)
 * ------------------------------------------------------------------------- */
static const uint8_t soil_tex_8x8[64] = {
    5, 5, 6, 5, 5, 4, 5, 5,
    5, 6, 5, 5, 4, 5, 5, 5,
    4, 5, 5, 5, 5, 5, 6, 5,
    5, 5, 4, 5, 6, 5, 5, 4,
    5, 5, 5, 6, 5, 5, 4, 5,
    6, 5, 5, 5, 5, 4, 5, 5,
    5, 4, 5, 5, 5, 5, 5, 6,
    5, 5, 5, 4, 5, 6, 5, 5,
};

/* Pre-baked solid quadtree sprites (64x64 solid draws as 2x2 of 32x32, saving 2KB!) */
static uint8_t spr_solid_32[512];
static uint8_t spr_solid_16[128];
static uint8_t spr_solid_8[32];

static void bake_solid_sprite(uint8_t *dst, uint16_t size) {
    uint16_t y, x;
    uint16_t w_bytes = size >> 1;
    for (y = 0; y < size; y++) {
        uint16_t ty = (y & 7u) << 3;
        uint8_t *row = dst + y * w_bytes;
        for (x = 0; x < size; x += 2u) {
            uint8_t c0 = soil_tex_8x8[ty + (x & 7u)];
            uint8_t c1 = soil_tex_8x8[ty + ((x + 1u) & 7u)];
            row[x >> 1] = (uint8_t)((c0 << 4) | c1);
        }
    }
}

/* -------------------------------------------------------------------------
 * Quadtree Terrain Data Structure
 * World: 320 x 192 (screen y = TERRAIN_Y0 .. TERRAIN_Y0 + 191)
 * Forest: 5 x 3 roots of 64x64 each
 *   Internal nodes per root: 21 (idx 0 = 64x64, 1..4 = 32x32, 5..20 = 16x16)
 *   Leaf slots per root:     64 (slot 0..63 = 8x8 children of nodes 5..20)
 * ------------------------------------------------------------------------- */
#define TERRAIN_Y0  24
#define TERRAIN_W   320
#define TERRAIN_H   192
#define QT_RX       5
#define QT_RY       3
#define QT_ROOTS    15

#define QT_EMPTY    0
#define QT_SOLID    1
#define QT_MIXED    2

#define LEAF_EMPTY  (-1)
#define LEAF_SOLID  (-2)
#define MAX_LEAVES  640
#define MAX_DL8     704

static uint8_t  qt_node[QT_ROOTS][21];
static int16_t  qt_leaf[QT_ROOTS][64];

static uint8_t *leaf_pool;          /* MAX_LEAVES * 32 bytes on heap (18,432 B) */
static int16_t  leaf_free_stack[MAX_LEAVES];
static int16_t  leaf_free_top;

/* Cached Quadtree Draw Lists (rebuilt only on map load / crater carve) */
typedef struct {
    uint8_t tx;   /* x / 8 (0..39) */
    uint8_t ty;   /* y / 8 (0..23) */
} QtPos;

typedef struct {
    uint8_t  tx;  /* x / 8 */
    uint8_t  ty;  /* y / 8 */
    uint8_t *spr; /* pointer to spr_solid_8 or leaf_pool[lid] */
} QtLeafDraw;

static QtPos      dl64[15];
static uint16_t   dl64_n;
static QtPos      dl32[60];
static uint16_t   dl32_n;
static QtPos      dl16[240];
static uint16_t   dl16_n;
static QtLeafDraw dl8[MAX_DL8];
static uint16_t   dl8_n;
static uint16_t   qt_total_nodes;

static void leaf_pool_reset(void) {
    int16_t i;
    for (i = 0; i < MAX_LEAVES; i++) {
        leaf_free_stack[i] = (int16_t)(MAX_LEAVES - 1 - i);
    }
    leaf_free_top = MAX_LEAVES;
}

static int16_t leaf_alloc(void) {
    if (leaf_free_top <= 0) return LEAF_EMPTY;
    leaf_free_top--;
    return leaf_free_stack[leaf_free_top];
}

static void leaf_free(int16_t lid) {
    if (lid >= 0 && leaf_free_top < MAX_LEAVES) {
        leaf_free_stack[leaf_free_top] = lid;
        leaf_free_top++;
    }
}

static uint8_t *leaf_ptr(int16_t lid) {
    return leaf_pool + ((uint16_t)lid << 5);
}

static void qt_free_subtree(uint16_t root, uint16_t idx, uint16_t level) {
    uint16_t q;
    if (level == 2u) {
        uint16_t base = (idx - 5u) << 2;
        for (q = 0; q < 4u; q++) {
            int16_t lid = qt_leaf[root][base + q];
            if (lid >= 0) leaf_free(lid);
            qt_leaf[root][base + q] = LEAF_EMPTY;
        }
    } else {
        uint16_t c0 = (idx << 2) + 1u;
        for (q = 0; q < 4u; q++) {
            uint16_t ci = c0 + q;
            if (qt_node[root][ci] == QT_MIXED) {
                qt_free_subtree(root, ci, level + 1u);
            }
            qt_node[root][ci] = QT_EMPTY;
        }
    }
}

/* Point solidity query directly against the Quadtree (terrain coords wx, wy) */
static bool qt_is_solid(int16_t wx, int16_t wy) {
    uint16_t rx, ry, root, lx, ly, q1, q2, q3, slot;
    uint8_t st;
    int16_t lid;

    if (wx < 0 || wx >= TERRAIN_W || wy < 0 || wy >= TERRAIN_H) return false;
    rx = (uint16_t)wx >> 6;
    ry = (uint16_t)wy >> 6;
    root = ry * 5u + rx;

    st = qt_node[root][0];
    if (st != QT_MIXED) return st == QT_SOLID;

    lx = (uint16_t)wx & 63u;
    ly = (uint16_t)wy & 63u;

    q1 = ((ly >> 5) << 1) | (lx >> 5);
    st = qt_node[root][1u + q1];
    if (st != QT_MIXED) return st == QT_SOLID;

    q2 = (((ly >> 4) & 1u) << 1) | ((lx >> 4) & 1u);
    st = qt_node[root][5u + (q1 << 2) + q2];
    if (st != QT_MIXED) return st == QT_SOLID;

    q3 = (((ly >> 3) & 1u) << 1) | ((lx >> 3) & 1u);
    slot = (q1 << 4) | (q2 << 2) | q3;
    lid = qt_leaf[root][slot];
    if (lid < 0) return lid == LEAF_SOLID;

    {
        uint8_t b = leaf_ptr(lid)[((ly & 7u) << 2) + ((lx & 7u) >> 1)];
        uint8_t pix = ((lx & 1u) == 0u) ? (uint8_t)(b >> 4) : (uint8_t)(b & 0x0fu);
        return pix != 0u;
    }
}

/* Carve crater parameters in statics to keep recursive stack frames minimal */
static int16_t g_cx, g_cy, g_r, g_rs, g_r2, g_rs2, g_rc2;

/* Circle vs square [nx..nx+sz-1] x [ny..ny+sz-1]:
 * returns 0 = outside r_scorch, 1 = partial overlap, 2 = fully inside r */
static uint8_t circle_box_test(int16_t nx, int16_t ny, int16_t sz) {
    int16_t x1 = nx + sz - 1;
    int16_t y1 = ny + sz - 1;
    int16_t dx, dy, adx0, adx1, ady0, ady1, fdx, fdy;

    if (g_cx < nx) dx = nx - g_cx;
    else if (g_cx > x1) dx = g_cx - x1;
    else dx = 0;

    if (g_cy < ny) dy = ny - g_cy;
    else if (g_cy > y1) dy = g_cy - y1;
    else dy = 0;

    if (dx > g_rs || dy > g_rs || (dx * dx + dy * dy) > g_rs2) return 0u;

    adx0 = g_cx - nx; if (adx0 < 0) adx0 = -adx0;
    adx1 = g_cx - x1; if (adx1 < 0) adx1 = -adx1;
    fdx = (adx0 > adx1) ? adx0 : adx1;

    ady0 = g_cy - ny; if (ady0 < 0) ady0 = -ady0;
    ady1 = g_cy - y1; if (ady1 < 0) ady1 = -ady1;
    fdy = (ady0 > ady1) ? ady0 : ady1;

    if (fdx <= g_r && fdy <= g_r && (fdx * fdx + fdy * fdy) <= g_r2) return 2u;
    return 1u;
}

static inline uint8_t carve_pixel(uint8_t p, int16_t ddx, int16_t ddy2) {
    if (p == 0u || ddx < -g_rs || ddx > g_rs) return p;
    {
        int16_t d2 = ddx * ddx + ddy2;
        if (d2 <= g_r2)  return 0u;
        if (d2 <= g_rc2) return 1u; /* Charcoal scorch inner rim */
        if (d2 <= g_rs2 && p != 1u) return 4u; /* Dark earth outer scorch */
    }
    return p;
}

static uint8_t qt_carve_leaf(uint16_t root, uint16_t slot, int16_t nx, int16_t ny) {
    int16_t lid = qt_leaf[root][slot];
    uint8_t hit;
    uint8_t *buf;
    int16_t ly, lx;
    uint16_t solid_cnt;

    if (lid == LEAF_EMPTY) return QT_EMPTY;

    hit = circle_box_test(nx, ny, 8);
    if (hit == 0u) return (lid == LEAF_SOLID) ? QT_SOLID : QT_MIXED;
    if (hit == 2u) {
        if (lid >= 0) leaf_free(lid);
        qt_leaf[root][slot] = LEAF_EMPTY;
        return QT_EMPTY;
    }

    if (lid == LEAF_SOLID) {
        lid = leaf_alloc();
        if (lid < 0) {
            qt_leaf[root][slot] = LEAF_EMPTY;
            return QT_EMPTY;
        }
        memcpy(leaf_ptr(lid), spr_solid_8, 32u);
        qt_leaf[root][slot] = lid;
    }

    buf = leaf_ptr(lid);
    solid_cnt = 0;
    for (ly = 0; ly < 8; ly++) {
        int16_t ddy = (ny + ly) - g_cy;
        int16_t ddy2 = ddy * ddy;
        uint8_t *row = buf + ((uint16_t)ly << 2);
        if (ddy < -g_rs || ddy > g_rs) {
            if (row[0] | row[1] | row[2] | row[3]) solid_cnt++;
            continue;
        }
        for (lx = 0; lx < 8; lx += 2) {
            uint8_t b = row[(uint16_t)lx >> 1];
            uint8_t p0 = carve_pixel((uint8_t)(b >> 4),    (nx + lx)     - g_cx, ddy2);
            uint8_t p1 = carve_pixel((uint8_t)(b & 0x0fu), (nx + lx + 1) - g_cx, ddy2);
            b = (uint8_t)((p0 << 4) | p1);
            row[(uint16_t)lx >> 1] = b;
            if (b != 0u) solid_cnt++;
        }
    }

    if (solid_cnt == 0u) {
        leaf_free(lid);
        qt_leaf[root][slot] = LEAF_EMPTY;
        return QT_EMPTY;
    }
    return QT_MIXED;
}

static uint8_t qt_carve_node(uint16_t root, uint16_t idx, uint16_t level,
                             int16_t nx, int16_t ny, int16_t sz) {
    uint8_t st = qt_node[root][idx];
    uint8_t hit;
    int16_t half;
    uint16_t q;
    uint8_t all_empty = 1u, all_solid = 1u;

    if (st == QT_EMPTY) return QT_EMPTY;

    hit = circle_box_test(nx, ny, sz);
    if (hit == 0u) return st;
    if (hit == 2u) {
        if (st == QT_MIXED) qt_free_subtree(root, idx, level);
        qt_node[root][idx] = QT_EMPTY;
        return QT_EMPTY;
    }

    if (st == QT_SOLID) {
        if (level == 2u) {
            uint16_t base = (idx - 5u) << 2;
            for (q = 0; q < 4u; q++) qt_leaf[root][base + q] = LEAF_SOLID;
        } else {
            uint16_t c0 = (idx << 2) + 1u;
            for (q = 0; q < 4u; q++) qt_node[root][c0 + q] = QT_SOLID;
        }
    }

    half = sz >> 1;
    for (q = 0; q < 4u; q++) {
        int16_t qx = nx + ((q & 1u) ? half : 0);
        int16_t qy = ny + ((q & 2u) ? half : 0);
        uint8_t cst;
        if (level == 2u) {
            cst = qt_carve_leaf(root, ((idx - 5u) << 2) + q, qx, qy);
        } else {
            cst = qt_carve_node(root, (idx << 2) + 1u + q, level + 1u, qx, qy, half);
        }
        if (cst != QT_EMPTY) all_empty = 0u;
        if (cst != QT_SOLID) all_solid = 0u;
    }

    st = all_empty ? QT_EMPTY : (all_solid ? QT_SOLID : QT_MIXED);
    qt_node[root][idx] = st;
    return st;
}

/* Rebuild flat draw lists directly from the Quadtree */
static void qt_collect_node(uint16_t root, uint16_t idx, uint16_t level,
                            uint8_t tx, uint8_t ty) {
    uint8_t st = qt_node[root][idx];
    uint8_t half_t;
    uint16_t q;

    if (st == QT_EMPTY) return;

    if (st == QT_SOLID) {
        if (level == 0u) {
            dl64[dl64_n].tx = tx; dl64[dl64_n].ty = ty; dl64_n++;
        } else if (level == 1u) {
            dl32[dl32_n].tx = tx; dl32[dl32_n].ty = ty; dl32_n++;
        } else {
            dl16[dl16_n].tx = tx; dl16[dl16_n].ty = ty; dl16_n++;
        }
        return;
    }

    half_t = (uint8_t)(4u >> level);
    if (level == 2u) {
        uint16_t base = (idx - 5u) << 2;
        for (q = 0; q < 4u; q++) {
            int16_t lid = qt_leaf[root][base + q];
            if (lid != LEAF_EMPTY && dl8_n < MAX_DL8) {
                dl8[dl8_n].tx = (uint8_t)(tx + (q & 1u));
                dl8[dl8_n].ty = (uint8_t)(ty + ((q >> 1) & 1u));
                dl8[dl8_n].spr = (lid == LEAF_SOLID) ? spr_solid_8 : leaf_ptr(lid);
                dl8_n++;
            }
        }
    } else {
        uint16_t c0 = (idx << 2) + 1u;
        for (q = 0; q < 4u; q++) {
            uint8_t cx = (uint8_t)(tx + ((q & 1u) ? half_t : 0u));
            uint8_t cy = (uint8_t)(ty + ((q & 2u) ? half_t : 0u));
            qt_collect_node(root, c0 + q, level + 1u, cx, cy);
        }
    }
}

static void qt_rebuild_drawlist(void) {
    uint16_t rx, ry;
    dl64_n = 0; dl32_n = 0; dl16_n = 0; dl8_n = 0;
    for (ry = 0; ry < QT_RY; ry++) {
        for (rx = 0; rx < QT_RX; rx++) {
            qt_collect_node(ry * 5u + rx, 0u, 0u, (uint8_t)(rx << 3), (uint8_t)(ry << 3));
        }
    }
    qt_total_nodes = dl64_n + dl32_n + dl16_n + dl8_n;
}

static void qt_carve_crater(int16_t cx, int16_t cy, int16_t radius) {
    int16_t rx0, rx1, ry0, ry1, rx, ry;
    g_cx = cx; g_cy = cy;
    g_r  = radius;
    g_rs = radius + 3;
    g_r2 = radius * radius;
    g_rc2 = (radius + 1) * (radius + 1);
    g_rs2 = g_rs * g_rs;

    rx0 = (cx - g_rs) >> 6; if (rx0 < 0) rx0 = 0;
    rx1 = (cx + g_rs) >> 6; if (rx1 >= QT_RX) rx1 = QT_RX - 1;
    ry0 = (cy - g_rs) >> 6; if (ry0 < 0) ry0 = 0;
    ry1 = (cy + g_rs) >> 6; if (ry1 >= QT_RY) ry1 = QT_RY - 1;

    for (ry = ry0; ry <= ry1; ry++) {
        for (rx = rx0; rx <= rx1; rx++) {
            qt_carve_node((uint16_t)(ry * 5 + rx), 0u, 0u, rx << 6, ry << 6, 64);
        }
    }
    qt_rebuild_drawlist();
}

/* -------------------------------------------------------------------------
 * Procedural Non-Heightmap Terrain Generator (via temporary 1-bit mask)
 * ------------------------------------------------------------------------- */
static void mask_span(uint8_t *mask, int16_t y, int16_t x0, int16_t x1, bool solid) {
    uint8_t *row;
    int16_t b0, b1, b;
    uint8_t m0, m1;

    if (y < 0 || y >= TERRAIN_H) return;
    if (x0 < 0) x0 = 0;
    if (x1 >= TERRAIN_W) x1 = TERRAIN_W - 1;
    if (x0 > x1) return;

    row = mask + (uint16_t)y * 40u;
    b0 = x0 >> 3;
    b1 = x1 >> 3;
    m0 = (uint8_t)(0xFFu << (x0 & 7));
    m1 = (uint8_t)(0xFFu >> (7 - (x1 & 7)));

    if (b0 == b1) {
        uint8_t m = (uint8_t)(m0 & m1);
        if (solid) row[b0] |= m;
        else       row[b0] &= (uint8_t)~m;
        return;
    }
    if (solid) {
        row[b0] |= m0;
        for (b = b0 + 1; b < b1; b++) row[b] = 0xFFu;
        row[b1] |= m1;
    } else {
        row[b0] &= (uint8_t)~m0;
        for (b = b0 + 1; b < b1; b++) row[b] = 0x00u;
        row[b1] &= (uint8_t)~m1;
    }
}

static int16_t isqrt16(int16_t n) {
    int16_t x = 0, bit = 16384;
    if (n <= 0) return 0;
    while (bit > n) bit >>= 2;
    while (bit != 0) {
        if (n >= x + bit) { n -= x + bit; x = (x >> 1) + bit; }
        else              { x >>= 1; }
        bit >>= 2;
    }
    return x;
}

static void mask_ellipse(uint8_t *mask, int16_t cx, int16_t cy,
                         int16_t rx, int16_t ry, bool solid) {
    int16_t dy;
    if (ry <= 0 || rx <= 0) return;
    for (dy = -ry; dy <= ry; dy++) {
        int16_t ady = (dy < 0) ? -dy : dy;
        int16_t sy = (ady * 127) / ry;
        int16_t cv = isqrt16(16129 - sy * sy);
        int16_t dx = (rx * cv) / 127;
        mask_span(mask, cy + dy, cx - dx, cx + dx, solid);
    }
}

static void mask_rect(uint8_t *mask, int16_t x0, int16_t y0,
                      int16_t x1, int16_t y1, bool solid) {
    int16_t y;
    for (y = y0; y <= y1; y++) mask_span(mask, y, x0, x1, solid);
}

static uint8_t mask_row_byte(const uint8_t *mask, int16_t wy, uint16_t tx) {
    if (wy < 0) return 0x00u;
    if (wy >= TERRAIN_H) return 0xFFu;
    return mask[(uint16_t)wy * 40u + tx];
}

/* Compact table-driven map primitives: type 0 = ellipse, 1 = rect */
typedef struct {
    uint8_t kind;  /* 0=ellipse(cx,cy,rx,ry), 1=rect(x0,y0,x1,y1) */
    uint8_t solid; /* 1=add, 0=carve */
    int16_t a, b, c, d;
} MapPrim;

static const MapPrim map0_prims[] = {
    /* Carve big central canyon arch tunnel -> natural overhanging bridge! */
    {0, 0, 160, 164, 42, 46},
    {1, 0, 134, 152, 186, 191},
    /* Raise right mountain dome & carve enclosed hollow cavern with grassy roof! */
    {0, 1, 276, 118, 52, 34},
    {0, 0, 272, 144, 28, 19},
    {0, 0, 238, 148, 22, 11},
    /* Paint floating sky-island on upper-left + satellite rock */
    {0, 1,  78,  56, 42, 15},
    {0, 1,  78,  70, 24, 14},
    {0, 1,  78,  82, 10,  9},
    {0, 1, 162,  42, 20, 10},
};

static const MapPrim map1_prims[] = {
    /* Twin cliff fortresses + TWO stacked bridges + hollow bunkers + watchtower */
    {1, 1,   0,  56, 106, 191},
    {1, 1, 214,  56, 319, 191},
    {0, 1,  54,  56,  54,  18},
    {0, 1, 266,  56,  54,  18},
    {1, 1,  96,  76, 224,  92},
    {0, 0, 160,  96,  46,  14},
    {1, 1,  96, 136, 224, 154},
    {0, 0, 160, 158,  48,  15},
    {0, 0,  54, 112,  28,  22},
    {1, 0,  76, 108, 112, 126},
    {0, 0, 266, 112,  28,  22},
    {1, 0, 208, 108, 244, 126},
    {0, 0,  54, 164,  24,  14},
    {0, 0, 266, 164,  24,  14},
    {0, 1, 160,  34,  34,  12},
    {0, 1, 160,  44,  16,  10},
};

static const MapPrim map2_prims[] = {
    /* Giant central hollow ring/donut island + 4 terraced floating islands */
    {0, 1, 160, 104, 58, 52},
    {0, 0, 160, 104, 30, 26},
    {0, 1,  56,  68, 44, 16},
    {0, 1,  56,  82, 24, 14},
    {0, 1,  56, 152, 46, 18},
    {0, 1,  56, 168, 26, 14},
    {0, 1, 264,  68, 44, 16},
    {0, 1, 264,  82, 24, 14},
    {0, 1, 264, 152, 46, 18},
    {0, 1, 264, 168, 26, 14},
    {1, 1,  96,  98, 112, 110},
    {1, 1, 208,  98, 224, 110},
};

static void apply_prims(uint8_t *mask, const MapPrim *prims, uint16_t count) {
    uint16_t i;
    for (i = 0; i < count; i++) {
        if (prims[i].kind == 0u) {
            mask_ellipse(mask, prims[i].a, prims[i].b, prims[i].c, prims[i].d, prims[i].solid != 0u);
        } else {
            mask_rect(mask, prims[i].a, prims[i].b, prims[i].c, prims[i].d, prims[i].solid != 0u);
        }
    }
}

static uint8_t current_map = 0;

static void generate_map(uint8_t map_id) {
    uint8_t *mask;
    uint16_t root, rx, ry, slot, idx, i;
    int16_t x, y;

    leaf_pool_reset();
    for (root = 0; root < QT_ROOTS; root++) {
        memset(qt_node[root], QT_EMPTY, 21u);
        for (i = 0; i < 64u; i++) qt_leaf[root][i] = LEAF_EMPTY;
    }

    /* Borrow top 7,680 bytes (240 leaf slots) of the empty leaf_pool for the
     * temporary 1-bit terrain mask. leaf_alloc() hands out slots 0, 1, 2...
     * upward (<= 400 initial boundary leaves), so it never overlaps mask! */
    mask = leaf_pool + ((uint16_t)(MAX_LEAVES - 240u) << 5);
    memset(mask, 0, 40u * TERRAIN_H);

    if (map_id == 0u) {
        for (x = 0; x < TERRAIN_W; x++) {
            int16_t h = 112
                      + ((sin_a((uint8_t)(x + 20)) * 22) >> 7)
                      + ((sin_a((uint8_t)(x * 2 + 90)) * 10) >> 7);
            if (x > 200) h -= (x - 200) >> 2;
            if (x > 110 && x < 210) {
                int16_t dx = x - 160;
                if (dx < 0) dx = -dx;
                h -= (50 - dx) >> 1;
            }
            if (h < 58) h = 58;
            if (h > 175) h = 175;
            for (y = h; y < TERRAIN_H; y++) {
                mask[(uint16_t)y * 40u + ((uint16_t)x >> 3)] |= (uint8_t)(1u << (x & 7));
            }
        }
        apply_prims(mask, map0_prims, (uint16_t)(sizeof(map0_prims) / sizeof(map0_prims[0])));
    } else if (map_id == 1u) {
        apply_prims(mask, map1_prims, (uint16_t)(sizeof(map1_prims) / sizeof(map1_prims[0])));
    } else {
        apply_prims(mask, map2_prims, (uint16_t)(sizeof(map2_prims) / sizeof(map2_prims[0])));
    }

    /* Convert 1-bit mask directly into Quadtree 8x8 leaves with grass/overhang art */
    for (ry = 0; ry < QT_RY; ry++) {
        for (rx = 0; rx < QT_RX; rx++) {
            root = ry * 5u + rx;
            for (slot = 0; slot < 64u; slot++) {
                uint16_t q1 = slot >> 4;
                uint16_t q2 = (slot >> 2) & 3u;
                uint16_t q3 = slot & 3u;
                int16_t wx0 = (int16_t)((rx << 6) + ((q1 & 1u) << 5) + ((q2 & 1u) << 4) + ((q3 & 1u) << 3));
                int16_t wy0 = (int16_t)((ry << 6) + (((q1 >> 1) & 1u) << 5) + (((q2 >> 1) & 1u) << 4) + (((q3 >> 1) & 1u) << 3));
                uint16_t tx = (uint16_t)wx0 >> 3;
                uint8_t or_all = 0u, and_all = 0xFFu;
                int16_t ly;

                for (ly = 0; ly < 8; ly++) {
                    uint8_t m = mask[(uint16_t)(wy0 + ly) * 40u + tx];
                    or_all |= m;
                    and_all &= m;
                }
                if (or_all == 0u) {
                    qt_leaf[root][slot] = LEAF_EMPTY;
                    continue;
                }
                if (and_all == 0xFFu) {
                    uint8_t ctx = 0xFFu;
                    int16_t cy;
                    for (cy = wy0 - 4; cy < wy0; cy++) {
                        if (cy < 0) ctx = 0u;
                        else ctx &= mask[(uint16_t)cy * 40u + tx];
                    }
                    for (cy = wy0 + 8; cy < wy0 + 10; cy++) {
                        if (cy < TERRAIN_H) ctx &= mask[(uint16_t)cy * 40u + tx];
                    }
                    if (ctx == 0xFFu) {
                        qt_leaf[root][slot] = LEAF_SOLID;
                        continue;
                    }
                }
                {
                    int16_t lid = leaf_alloc();
                    uint8_t *buf;
                    int16_t lx;
                    if (lid < 0) {
                        qt_leaf[root][slot] = LEAF_SOLID;
                        continue;
                    }
                    qt_leaf[root][slot] = lid;
                    buf = leaf_ptr(lid);
                    for (ly = 0; ly < 8; ly++) {
                        int16_t wy = wy0 + ly;
                        uint8_t m0 = mask[(uint16_t)wy * 40u + tx];
                        uint8_t *row = buf + ((uint16_t)ly << 2);
                        if (m0 == 0u) {
                            row[0] = 0u; row[1] = 0u; row[2] = 0u; row[3] = 0u;
                            continue;
                        }
                        {
                            /* 8-pixel-wide bitmask edge classification (0 per-pixel calls!) */
                            uint8_t u1 = mask_row_byte(mask, wy - 1, tx);
                            uint8_t u2 = mask_row_byte(mask, wy - 2, tx);
                            uint8_t u3 = mask_row_byte(mask, wy - 3, tx);
                            uint8_t u4 = mask_row_byte(mask, wy - 4, tx);
                            uint8_t d1 = mask_row_byte(mask, wy + 1, tx);
                            uint8_t d2 = mask_row_byte(mask, wy + 2, tx);
                            uint8_t g1 = (uint8_t)(m0 & (uint8_t)~(u1 & u2));
                            uint8_t g2 = (uint8_t)(m0 & (uint8_t)~(u3 & u4));
                            uint8_t o1 = (uint8_t)(m0 & (uint8_t)~d1);
                            uint8_t o2 = (uint8_t)(m0 & (uint8_t)~d2);
                            uint16_t ty_off = (uint16_t)ly << 3;
                            for (lx = 0; lx < 8; lx += 2) {
                                uint8_t b0 = (uint8_t)(1u << lx);
                                uint8_t b1 = (uint8_t)(b0 << 1);
                                uint8_t c0 = 0u, c1 = 0u;
                                if (m0 & b0) {
                                    c0 = (g1 & b0) ? 8u : (g2 & b0) ? 7u :
                                         (o1 & b0) ? 2u : (o2 & b0) ? 3u :
                                         soil_tex_8x8[ty_off + (uint16_t)lx];
                                }
                                if (m0 & b1) {
                                    c1 = (g1 & b1) ? 8u : (g2 & b1) ? 7u :
                                         (o1 & b1) ? 2u : (o2 & b1) ? 3u :
                                         soil_tex_8x8[ty_off + (uint16_t)(lx + 1)];
                                }
                                row[(uint16_t)lx >> 1] = (uint8_t)((c0 << 4) | c1);
                            }
                        }
                    }
                }
            }

            /* Bottom-up Quadtree coarsening: 8x8 -> 16x16 -> 32x32 -> 64x64 */
            for (idx = 5u; idx <= 20u; idx++) {
                uint16_t b = (idx - 5u) << 2;
                int16_t l0 = qt_leaf[root][b], l1 = qt_leaf[root][b + 1u];
                int16_t l2 = qt_leaf[root][b + 2u], l3 = qt_leaf[root][b + 3u];
                if (l0 == LEAF_EMPTY && l1 == LEAF_EMPTY && l2 == LEAF_EMPTY && l3 == LEAF_EMPTY)
                    qt_node[root][idx] = QT_EMPTY;
                else if (l0 == LEAF_SOLID && l1 == LEAF_SOLID && l2 == LEAF_SOLID && l3 == LEAF_SOLID)
                    qt_node[root][idx] = QT_SOLID;
                else
                    qt_node[root][idx] = QT_MIXED;
            }
            for (idx = 4u; idx > 0u; idx--) {
                uint16_t c0 = (idx << 2) + 1u;
                uint8_t s0 = qt_node[root][c0], s1 = qt_node[root][c0 + 1u];
                uint8_t s2 = qt_node[root][c0 + 2u], s3 = qt_node[root][c0 + 3u];
                if (s0 == QT_EMPTY && s1 == QT_EMPTY && s2 == QT_EMPTY && s3 == QT_EMPTY)
                    qt_node[root][idx] = QT_EMPTY;
                else if (s0 == QT_SOLID && s1 == QT_SOLID && s2 == QT_SOLID && s3 == QT_SOLID)
                    qt_node[root][idx] = QT_SOLID;
                else
                    qt_node[root][idx] = QT_MIXED;
            }
            {
                uint8_t s0 = qt_node[root][1], s1 = qt_node[root][2];
                uint8_t s2 = qt_node[root][3], s3 = qt_node[root][4];
                if (s0 == QT_EMPTY && s1 == QT_EMPTY && s2 == QT_EMPTY && s3 == QT_EMPTY)
                    qt_node[root][0] = QT_EMPTY;
                else if (s0 == QT_SOLID && s1 == QT_SOLID && s2 == QT_SOLID && s3 == QT_SOLID)
                    qt_node[root][0] = QT_SOLID;
                else
                    qt_node[root][0] = QT_MIXED;
            }
        }
    }

    qt_rebuild_drawlist();
}

/* -------------------------------------------------------------------------
 * Sprites: Sky, Clouds, Mountains, Water, Reticle, Missile, FX, Quadtree Grid
 * ------------------------------------------------------------------------- */
static uint8_t spr_mist_strip[256]; /* 32x16 dithered transition */
static uint8_t spr_mist_solid[256]; /* 32x16 solid color 9 */
static uint8_t spr_water_deep[320]; /* 64x10 deep water (drawn twice vertically) */
static uint8_t spr_wave_32x8[128];  /* 32x8 animated wave crest */
static uint8_t spr_mtn_32x20[320];  /* 32x20 distant silhouette peak */
static uint8_t spr_cloud_24x8[96];  /* 24x8 fluffy cloud */
static uint8_t spr_sun_16x16[128];  /* 16x16 sun */

/* Quadtree debug wireframe sprites (200 B total) */
static uint8_t spr_qt_h64[32];  /* 64x1 yellow */
static uint8_t spr_qt_v64[64];  /* 2x64 yellow */
static uint8_t spr_qt_h32[16];  /* 32x1 orange */
static uint8_t spr_qt_v32[32];  /* 2x32 orange */
static uint8_t spr_qt_h16[8];   /* 16x1 cyan */
static uint8_t spr_qt_v16[16];  /* 2x16 cyan */
static uint8_t spr_qt_box8[32]; /* 8x8 hollow white outline */

/* Gameplay sprites */
static const uint8_t spr_cursor_a[40] = {
    0x00, 0x0E, 0xE0, 0x00,  0x00, 0x0F, 0xF0, 0x00,
    0x00, 0x1E, 0xE1, 0x00,  0x0E, 0x10, 0x01, 0xE0,
    0xEF, 0x0C, 0xC0, 0xFE,  0xEF, 0x0C, 0xC0, 0xFE,
    0x0E, 0x10, 0x01, 0xE0,  0x00, 0x1E, 0xE1, 0x00,
    0x00, 0x0F, 0xF0, 0x00,  0x00, 0x0E, 0xE0, 0x00,
};

static const uint8_t spr_cursor_b[40] = {
    0x00, 0x0D, 0xD0, 0x00,  0x00, 0x0E, 0xE0, 0x00,
    0x00, 0x1F, 0xF1, 0x00,  0x0D, 0x10, 0x01, 0xD0,
    0xDE, 0x0F, 0xF0, 0xED,  0xDE, 0x0F, 0xF0, 0xED,
    0x0D, 0x10, 0x01, 0xD0,  0x00, 0x1F, 0xF1, 0x00,
    0x00, 0x0E, 0xE0, 0x00,  0x00, 0x0D, 0xD0, 0x00,
};

static const uint8_t spr_missile_6x6[18] = {
    0x01, 0xCC, 0x10,  0x1C, 0xEE, 0xC1,  0xCE, 0xFF, 0xEC,
    0xCE, 0xFF, 0xEC,  0x1C, 0xDD, 0xC1,  0x01, 0xCC, 0x10,
};

static const uint8_t spr_dot_4x4_yel[8]  = { 0x01, 0x10, 0x1E, 0xE1, 0x1E, 0xE1, 0x01, 0x10 };
static const uint8_t spr_dot_4x4_wht[8]  = { 0x0F, 0xF0, 0xFF, 0xFF, 0xFF, 0xFF, 0x0F, 0xF0 };
static const uint8_t spr_dot_4x4_org[8]  = { 0x0D, 0xD0, 0xDE, 0xED, 0xDD, 0xDD, 0x0C, 0xC0 };
static const uint8_t spr_dot_4x4_dirt[8] = { 0x04, 0x50, 0x56, 0x54, 0x45, 0x45, 0x04, 0x10 };
static const uint8_t spr_dot_4x4_wtr[8]  = { 0x0F, 0xF0, 0xFB, 0xBF, 0xBB, 0xBB, 0x0B, 0xB0 };

static const uint8_t spr_arrow_6x6[18] = {
    0x00, 0x11, 0x00,  0x01, 0xEE, 0x10,  0x1E, 0xFF, 0xE1,
    0x1E, 0xFF, 0xE1,  0x01, 0xCC, 0x10,  0x00, 0x11, 0x00,
};

static uint8_t spr_blast_16[128];
static uint8_t spr_blast_24[288];

static void put_px4(uint8_t *buf, uint16_t w_bytes, int16_t x, int16_t y, uint8_t c) {
    uint8_t *p = buf + (uint16_t)y * w_bytes + ((uint16_t)x >> 1);
    if ((x & 1) == 0) *p = (uint8_t)((*p & 0x0fu) | (c << 4));
    else              *p = (uint8_t)((*p & 0xf0u) | (c & 0x0fu));
}

static void bake_circle(uint8_t *buf, int16_t sz, int16_t r_out,
                        int16_t r0, int16_t r1, int16_t r2,
                        uint8_t c0, uint8_t c1, uint8_t c2, uint8_t c3) {
    int16_t y, x, mid = (sz - 1) >> 1;
    uint16_t wb = (uint16_t)sz >> 1;
    memset(buf, 0, (size_t)wb * (size_t)sz);
    for (y = 0; y < sz; y++) {
        int16_t dy = y - mid;
        for (x = 0; x < sz; x++) {
            int16_t dx = x - mid;
            int16_t d2 = dx * dx + dy * dy;
            if (d2 <= r_out) {
                uint8_t c = (d2 <= r0) ? c0 : (d2 <= r1) ? c1 : (d2 <= r2) ? c2 : c3;
                put_px4(buf, wb, x, y, c);
            }
        }
    }
}

static void bake_sprites(void) {
    int16_t y, x;

    bake_solid_sprite(spr_solid_32, 32u);
    bake_solid_sprite(spr_solid_16, 16u);
    bake_solid_sprite(spr_solid_8,  8u);

    /* Sky mist dither & solid */
    memset(spr_mist_strip, 0, sizeof(spr_mist_strip));
    for (y = 0; y < 16; y++) {
        for (x = 0; x < 32; x++) {
            if (((x + y * 3) & 3) < (y >> 2)) put_px4(spr_mist_strip, 16u, x, y, 9u);
        }
    }
    memset(spr_mist_solid, 0x99, sizeof(spr_mist_solid));

    /* Deep water (64x10) */
    for (y = 0; y < 10; y++) {
        uint8_t fill = (y < 2) ? 0xBBu : ((y & 3) == 1) ? 0xABu : 0xAAu;
        memset(spr_water_deep + (uint16_t)y * 32u, fill, 32u);
    }

    /* Animated wave crest (32x8) */
    memset(spr_wave_32x8, 0, sizeof(spr_wave_32x8));
    for (x = 0; x < 32; x++) {
        int16_t wy = 2 + ((sin_a((uint8_t)(x << 3)) * 2) >> 7);
        for (y = wy; y < 8; y++) {
            uint8_t c = (y == wy) ? 15u : ((y == wy + 1) ? 11u : 10u);
            put_px4(spr_wave_32x8, 16u, x, y, c);
        }
    }

    /* Distant mountain silhouette (32x20) */
    memset(spr_mtn_32x20, 0, sizeof(spr_mtn_32x20));
    for (y = 0; y < 20; y++) {
        int16_t half = (y * 16) / 20;
        for (x = 16 - half; x <= 16 + half && x < 32; x++) {
            if (x >= 0) put_px4(spr_mtn_32x20, 16u, x, y, (x < 16) ? 10u : 11u);
        }
    }

    /* Fluffy cloud (24x8) */
    memset(spr_cloud_24x8, 0, sizeof(spr_cloud_24x8));
    for (y = 0; y < 8; y++) {
        for (x = 0; x < 24; x++) {
            int16_t d0 = (x - 7) * (x - 7) + (y - 4) * (y - 4) * 3;
            int16_t d1 = (x - 13) * (x - 13) + (y - 3) * (y - 3) * 3;
            int16_t d2 = (x - 18) * (x - 18) + (y - 5) * (y - 5) * 3;
            if (d0 <= 26 || d1 <= 30 || d2 <= 22) {
                put_px4(spr_cloud_24x8, 12u, x, y, (y >= 6) ? 9u : 15u);
            }
        }
    }

    bake_circle(spr_sun_16x16, 16,  42, 18, 42, 42, 15u, 14u, 14u, 14u);
    bake_circle(spr_blast_16,  16,  56, 14, 30, 44, 15u, 14u, 13u, 12u);
    bake_circle(spr_blast_24,  24, 132, 32, 68, 104, 15u, 14u, 13u, 12u);

    /* Quadtree debug wireframe sprites */
    memset(spr_qt_h64, 0xEE, sizeof(spr_qt_h64));
    memset(spr_qt_v64, 0xE0, sizeof(spr_qt_v64));
    memset(spr_qt_h32, 0xDD, sizeof(spr_qt_h32));
    memset(spr_qt_v32, 0xD0, sizeof(spr_qt_v32));
    memset(spr_qt_h16, 0xBB, sizeof(spr_qt_h16));
    memset(spr_qt_v16, 0xB0, sizeof(spr_qt_v16));
    memset(spr_qt_box8, 0, sizeof(spr_qt_box8));
    memset(spr_qt_box8, 0xFF, 4u);
    memset(spr_qt_box8 + 28, 0xFF, 4u);
    for (y = 1; y < 7; y++) {
        spr_qt_box8[(uint16_t)y * 4u] = 0xF0;
        spr_qt_box8[(uint16_t)y * 4u + 3u] = 0x0F;
    }
}

/* -------------------------------------------------------------------------
 * Compact Table-Driven 3x5 HUD Strip (320x9 = 1,440 B, 2 DRW cycles/frame!)
 * ------------------------------------------------------------------------- */
static uint8_t hud_strip_l[720]; /* 160x9 */
static uint8_t hud_strip_r[720]; /* 160x9 */
static bool hud_dirty = true;

/* Verified 3x5 pixel font bitmasks (5 rows x 3 bits, MSB first) */
static const uint16_t font_digits[10] = {
    0x7B6F, 0x2C97, 0x73E7, 0x73CF, 0x5BC9, 0x79CF, 0x79EF, 0x7292, 0x7BEF, 0x7BCF
};
static const uint16_t font_alpha[26] = {
    0x2BED, 0x6BAE, 0x7927, 0x6B6E, 0x79A7, 0x79A4, 0x796F, 0x5BED, 0x7497,
    0x126F, 0x5BAD, 0x4927, 0x5FED, 0x7B6D, 0x7B6F, 0x7BE4, 0x7B79, 0x6BAD,
    0x79CF, 0x7492, 0x5B6F, 0x5B6A, 0x5BFD, 0x5AAD, 0x5A92, 0x72A7
};

static uint16_t glyph3x5(char ch) {
    if (ch >= '0' && ch <= '9') return font_digits[ch - '0'];
    if (ch >= 'A' && ch <= 'Z') return font_alpha[ch - 'A'];
    if (ch == ':') return 0x0410;
    if (ch == '[') return 0x6926;
    if (ch == ']') return 0x324B;
    return 0x0000;
}

static void hud_put_px(int16_t x, int16_t y, uint8_t col) {
    if (x < 0 || x >= 320 || y < 0 || y >= 9) return;
    if (x < 160) put_px4(hud_strip_l, 80u, x, y, col);
    else         put_px4(hud_strip_r, 80u, x - 160, y, col);
}

static int16_t hud_draw_str(int16_t x, int16_t y, const char *s, uint8_t col) {
    while (*s) {
        uint16_t g = glyph3x5(*s);
        int16_t gy, gx;
        for (gy = 0; gy < 5; gy++) {
            uint16_t row = (g >> (12 - gy * 3)) & 7u;
            for (gx = 0; gx < 3; gx++) {
                if (row & (uint16_t)(4u >> gx)) {
                    hud_put_px(x + gx, y + gy, col);
                }
            }
        }
        x += 4;
        s++;
    }
    return x;
}

static int16_t hud_draw_num(int16_t x, int16_t y, uint16_t val, uint8_t col) {
    char buf[6], tmp[6];
    int16_t n = 0, i, v = (int16_t)val;
    if (v == 0) {
        buf[0] = '0'; buf[1] = '\0';
    } else {
        while (v > 0 && n < 5) { tmp[n++] = (char)('0' + (v % 10)); v /= 10; }
        for (i = 0; i < n; i++) buf[i] = tmp[n - 1 - i];
        buf[n] = '\0';
    }
    return hud_draw_str(x, y, buf, col);
}

/* -------------------------------------------------------------------------
 * Sound Effects
 * ------------------------------------------------------------------------- */
static void sfx_tick(uint16_t freq) {
    c16_snc(0);
    c16_sng(C16_SNG_AD(0, 2), C16_SNG_VTSR(8, C16_WAVE_PULSE, 2, 2));
    c16_snp(freq, 40);
}

static void sfx_launch(void) {
    c16_snc(0);
    c16_sng(C16_SNG_AD(0, 5), C16_SNG_VTSR(12, C16_WAVE_SAWTOOTH, 4, 4));
    c16_snp(340, 140);
    c16_snc(1);
    c16_sng(C16_SNG_AD(0, 4), C16_SNG_VTSR(10, C16_WAVE_NOISE, 3, 4));
    c16_snp(900, 110);
}

static void sfx_explode(bool mega) {
    if (mega) {
        c16_snc(1);
        c16_sng(C16_SNG_AD(0, 12), C16_SNG_VTSR(15, C16_WAVE_NOISE, 6, 10));
        c16_snp(140, 380);
        c16_snc(2);
        c16_sng(C16_SNG_AD(0, 8), C16_SNG_VTSR(14, C16_WAVE_TRIANGLE, 5, 8));
        c16_snp(65, 320);
    } else {
        c16_snc(1);
        c16_sng(C16_SNG_AD(0, 9), C16_SNG_VTSR(15, C16_WAVE_NOISE, 6, 10));
        c16_snp(220, 260);
        c16_snc(2);
        c16_sng(C16_SNG_AD(0, 8), C16_SNG_VTSR(14, C16_WAVE_TRIANGLE, 5, 8));
        c16_snp(95, 200);
    }
}

static void sfx_splash(void) {
    c16_snc(1);
    c16_sng(C16_SNG_AD(0, 6), C16_SNG_VTSR(11, C16_WAVE_NOISE, 3, 6));
    c16_snp(1400, 160);
}

/* -------------------------------------------------------------------------
 * Gameplay State: Player Cursor, Aiming, Missiles, Explosions, Particles
 * ------------------------------------------------------------------------- */
#define STATE_MOVE   0
#define STATE_AIM    1
#define STATE_FLIGHT 2

#define WPN_BAZOOKA  0
#define WPN_CLUSTER  1
#define WPN_MEGA     2

#define FP_SHIFT     5
#define LAUNCH_SPEED 156   /* ~4.875 px/frame */
#define GRAVITY_ACC  3     /* 3/32 = 0.09375 px/frame^2 */

typedef struct {
    bool    active;
    int16_t x, y, vx, vy;
    int16_t radius;
    bool    is_cluster;
    uint8_t age;
} Missile;

#define MAX_MISSILES 4
static Missile missiles[MAX_MISSILES];

typedef struct {
    bool    active;
    int16_t x, y, vx, vy;
    uint8_t life;
    uint8_t kind;     /* 0=smoke, 1=spark, 2=dirt, 3=water */
} Particle;

#define MAX_PARTICLES 24
static Particle particles[MAX_PARTICLES];
static uint8_t  part_next = 0;

typedef struct {
    bool    active;
    int16_t x, y;
    uint8_t timer;
    bool    big;
} BlastFx;

#define MAX_BLASTS 4
static BlastFx blasts[MAX_BLASTS];

static uint8_t  game_state = STATE_MOVE;
static uint8_t  weapon_id  = WPN_BAZOOKA;
static bool     qt_overlay = false;
static int16_t  player_x   = 118;
static int16_t  player_y   = 76;
static uint8_t  aim_angle  = 224;
static uint16_t frame_cnt  = 0;
static uint8_t  shake_tmr  = 0;
static uint16_t prev_pad   = 0;

static void spawn_particle(int16_t sx, int16_t sy, int16_t vx, int16_t vy,
                           uint8_t life, uint8_t kind) {
    Particle *p = &particles[part_next];
    part_next = (uint8_t)((part_next + 1u) % MAX_PARTICLES);
    p->active = true;
    p->x = sx << FP_SHIFT;
    p->y = sy << FP_SHIFT;
    p->vx = vx;
    p->vy = vy;
    p->life = life;
    p->kind = kind;
}

static void spawn_blast(int16_t sx, int16_t sy, bool big) {
    uint16_t i;
    for (i = 0; i < MAX_BLASTS; i++) {
        if (!blasts[i].active) {
            blasts[i].active = true;
            blasts[i].x = sx;
            blasts[i].y = sy;
            blasts[i].timer = 12u;
            blasts[i].big = big;
            return;
        }
    }
}

static void launch_missile(int16_t sx, int16_t sy, int16_t vx, int16_t vy,
                           int16_t radius, bool is_cluster) {
    uint16_t i;
    for (i = 0; i < MAX_MISSILES; i++) {
        if (!missiles[i].active) {
            missiles[i].active = true;
            missiles[i].x = sx << FP_SHIFT;
            missiles[i].y = sy << FP_SHIFT;
            missiles[i].vx = vx;
            missiles[i].vy = vy;
            missiles[i].radius = radius;
            missiles[i].is_cluster = is_cluster;
            missiles[i].age = 0;
            return;
        }
    }
}

static void detonate_missile(Missile *m, int16_t sx, int16_t sy) {
    int16_t i;
    m->active = false;
    qt_carve_crater(sx, sy - TERRAIN_Y0, m->radius);
    hud_dirty = true;
    spawn_blast(sx, sy, m->radius >= 16);
    shake_tmr = (m->radius >= 16) ? 12u : 8u;
    sfx_explode(m->radius >= 16);

    for (i = 0; i < 12; i++) {
        uint8_t ang = (uint8_t)(i * 21 + (int16_t)(frame_cnt & 15u));
        int16_t spd = 48 + (int16_t)c16_rnd(72);
        spawn_particle(sx, sy,
                       (cos_a(ang) * spd) >> 7,
                       ((sin_a(ang) * spd) >> 7) - 36,
                       (uint8_t)(16u + (i & 7u) * 2u),
                       (uint8_t)((i & 1) ? 1u : 2u));
    }

    if (m->is_cluster) {
        launch_missile(sx, sy - 4, -56, -112, 10, false);
        launch_missile(sx, sy - 4,   0, -132, 10, false);
        launch_missile(sx, sy - 4,  56, -112, 10, false);
    }
}

static void update_hud(void) {
    int16_t x;
    memset(hud_strip_l, 0x11, 80u * 8u);
    memset(hud_strip_r, 0x11, 80u * 8u);
    memset(hud_strip_l + 80u * 8u, 0xAA, 80u);
    memset(hud_strip_r + 80u * 8u, 0xAA, 80u);

    x = 4;
    if (game_state == STATE_MOVE)      x = hud_draw_str(x, 2, "MOVE", 8u);
    else if (game_state == STATE_AIM)  x = hud_draw_str(x, 2, "AIM ", 14u);
    else                               x = hud_draw_str(x, 2, "FIRE", 13u);

    x += 6;
    if (weapon_id == WPN_BAZOOKA)      x = hud_draw_str(x, 2, "WPN:BAZ", 15u);
    else if (weapon_id == WPN_CLUSTER) x = hud_draw_str(x, 2, "WPN:CLS", 13u);
    else                               x = hud_draw_str(x, 2, "WPN:MGA", 12u);

    x += 8;
    if (current_map == 0u)             x = hud_draw_str(x, 2, "MAP:ARCH", 11u);
    else if (current_map == 1u)        x = hud_draw_str(x, 2, "MAP:FORT", 11u);
    else                               x = hud_draw_str(x, 2, "MAP:RING", 11u);

    x = 184;
    x = hud_draw_str(x, 2, "QT:", 14u);
    x = hud_draw_num(x, 2, qt_total_nodes, 15u);
    if (qt_overlay) {
        hud_draw_str(x + 6, 2, "[GRID]", 8u);
    } else {
        hud_draw_str(240, 2, "A:AIM B:WPN SEL:QT", 9u);
    }
    hud_dirty = false;
}

static void update_input(void) {
    uint16_t pad = c16_pad1();
    uint16_t pressed = pad & (uint16_t)~prev_pad;
    prev_pad = pad;

    if (pressed & C16_BTN_SELECT) {
        qt_overlay = !qt_overlay;
        hud_dirty = true;
        sfx_tick(qt_overlay ? 880 : 520);
    }
    if (pressed & C16_BTN_START) {
        uint16_t i;
        current_map = (uint8_t)((current_map + 1u) % 3u);
        for (i = 0; i < MAX_MISSILES; i++) missiles[i].active = false;
        for (i = 0; i < MAX_BLASTS; i++) blasts[i].active = false;
        game_state = STATE_MOVE;
        generate_map(current_map);
        hud_dirty = true;
        sfx_tick(660);
        return;
    }

    if (game_state == STATE_MOVE) {
        if (pad & C16_BTN_LEFT)  player_x -= 2;
        if (pad & C16_BTN_RIGHT) player_x += 2;
        if (pad & C16_BTN_UP)    player_y -= 2;
        if (pad & C16_BTN_DOWN)  player_y += 2;

        if (player_x < 6)   player_x = 6;
        if (player_x > 313) player_x = 313;
        if (player_y < 14)  player_y = 14;
        if (player_y > 210) player_y = 210;

        if (pressed & C16_BTN_B) {
            weapon_id = (uint8_t)((weapon_id + 1u) % 3u);
            hud_dirty = true;
            sfx_tick(740);
        }
        if (pressed & C16_BTN_A) {
            game_state = STATE_AIM;
            hud_dirty = true;
            sfx_tick(960);
        }
    } else if (game_state == STATE_AIM) {
        if (pad & C16_BTN_LEFT)  aim_angle = (uint8_t)(aim_angle - 2u);
        if (pad & C16_BTN_RIGHT) aim_angle = (uint8_t)(aim_angle + 2u);
        if (pad & C16_BTN_UP) {
            aim_angle = (uint8_t)(aim_angle + ((cos_a(aim_angle) >= 0) ? -2 : 2));
        }
        if (pad & C16_BTN_DOWN) {
            aim_angle = (uint8_t)(aim_angle + ((cos_a(aim_angle) >= 0) ? 2 : -2));
        }

        if (pressed & C16_BTN_B) {
            game_state = STATE_MOVE;
            hud_dirty = true;
            sfx_tick(440);
        } else if (pressed & C16_BTN_A) {
            int16_t vx = (cos_a(aim_angle) * LAUNCH_SPEED) >> 7;
            int16_t vy = (sin_a(aim_angle) * LAUNCH_SPEED) >> 7;
            int16_t rad = (weapon_id == WPN_MEGA) ? 22 : ((weapon_id == WPN_CLUSTER) ? 12 : 14);
            launch_missile(player_x, player_y, vx, vy, rad, weapon_id == WPN_CLUSTER);
            game_state = STATE_FLIGHT;
            hud_dirty = true;
            sfx_launch();
        }
    }
}

static void update_simulation(void) {
    uint16_t i;
    bool any_missile = false;

    for (i = 0; i < MAX_MISSILES; i++) {
        Missile *m = &missiles[i];
        int16_t step;
        if (!m->active) continue;
        any_missile = true;

        m->vy += GRAVITY_ACC;
        if (m->vy > 280) m->vy = 280;
        m->age++;

        for (step = 0; step < 4; step++) {
            int16_t sx, sy;
            m->x += (m->vx >> 2);
            m->y += (m->vy >> 2);
            sx = m->x >> FP_SHIFT;
            sy = m->y >> FP_SHIFT;

            if (sx < -8 || sx >= 328) { m->active = false; break; }
            if (sy >= 216) {
                int16_t k;
                m->active = false;
                sfx_splash();
                for (k = 0; k < 8; k++) {
                    spawn_particle(sx, 214, (k - 4) * 14, -48 - (int16_t)c16_rnd(48), 18u, 3u);
                }
                break;
            }
            if (sy >= TERRAIN_Y0 && m->age >= 2u && qt_is_solid(sx, sy - TERRAIN_Y0)) {
                detonate_missile(m, sx, sy);
                break;
            }
        }

        if (m->active && (frame_cnt & 1u) == 0u) {
            spawn_particle(m->x >> FP_SHIFT, m->y >> FP_SHIFT, 0, -6, 14u, 0u);
        }
    }

    if (game_state == STATE_FLIGHT && !any_missile) {
        game_state = STATE_MOVE;
        hud_dirty = true;
    }

    for (i = 0; i < MAX_PARTICLES; i++) {
        Particle *p = &particles[i];
        if (!p->active) continue;
        p->x += p->vx;
        p->y += p->vy;
        if (p->kind >= 2u) p->vy += 4;
        else if (p->kind == 1u) p->vy += 2;
        if (p->life <= 1u) p->active = false;
        else               p->life--;
    }

    for (i = 0; i < MAX_BLASTS; i++) {
        if (blasts[i].active) {
            if (blasts[i].timer <= 1u) blasts[i].active = false;
            else                       blasts[i].timer--;
        }
    }
    if (shake_tmr > 0u) shake_tmr--;
}

static void draw_qt_list_wire(const QtPos *list, uint16_t count,
                              int16_t sz, int16_t shx, int16_t shy,
                              const uint8_t *hbar, const uint8_t *vbar) {
    uint16_t i;
    int16_t off = sz - 1;
    if (count == 0u) return;
    if (sz == 16)      c16_spr(8, 1);
    else if (sz == 32) c16_spr(16, 1);
    else               c16_spr(32, 1);
    for (i = 0; i < count; i++) {
        int16_t bx = ((int16_t)list[i].tx << 3) + shx;
        int16_t by = ((int16_t)list[i].ty << 3) + TERRAIN_Y0 + shy;
        c16_drw(bx, by, hbar);
        c16_drw(bx, by + off, hbar);
    }
    if (sz == 16)      c16_spr(1, 16);
    else if (sz == 32) c16_spr(1, 32);
    else               c16_spr(1, 64);
    for (i = 0; i < count; i++) {
        int16_t bx = ((int16_t)list[i].tx << 3) + shx;
        int16_t by = ((int16_t)list[i].ty << 3) + TERRAIN_Y0 + shy;
        c16_drw(bx, by, vbar);
        c16_drw(bx + off, by, vbar);
    }
}

static void render_frame(void) {
    int16_t shx = 0, shy = 0;
    uint16_t i;

    if (shake_tmr > 0u) {
        int16_t amp = (shake_tmr > 6u) ? 3 : 2;
        shx = ((frame_cnt & 1u) ? amp : -amp);
        shy = ((frame_cnt & 2u) ? amp : -amp);
    }

    c16_cls();
    c16_bgc(0);
    c16_flip(0, 0);

    /* 1. Horizon sky mist gradient + sun + drifting clouds + distant mountains */
    c16_spr(16, 16);
    for (i = 0; i < 10u; i++) {
        int16_t bx = (int16_t)(i << 5);
        c16_drw(bx, 144 + shy, spr_mist_strip);
        c16_drw(bx, 160 + shy, spr_mist_solid);
        c16_drw(bx, 176 + shy, spr_mist_solid);
        c16_drw(bx, 192 + shy, spr_mist_solid);
        c16_drw(bx, 200 + shy, spr_mist_solid);
    }

    c16_spr(8, 16);
    c16_drw(282, 22, spr_sun_16x16);

    c16_spr(12, 8);
    c16_drw((int16_t)(((frame_cnt >> 2) + 20u) % 344u) - 24,  24, spr_cloud_24x8);
    c16_drw((int16_t)(((frame_cnt >> 3) + 140u) % 344u) - 24, 42, spr_cloud_24x8);
    c16_drw((int16_t)(((frame_cnt >> 2) + 230u) % 344u) - 24, 30, spr_cloud_24x8);

    c16_spr(16, 20);
    c16_drw(8   + shx, 196 + shy, spr_mtn_32x20);
    c16_drw(62  + shx, 198 + shy, spr_mtn_32x20);
    c16_drw(128 + shx, 194 + shy, spr_mtn_32x20);
    c16_drw(188 + shx, 197 + shy, spr_mtn_32x20);
    c16_drw(248 + shx, 195 + shy, spr_mtn_32x20);
    c16_drw(290 + shx, 199 + shy, spr_mtn_32x20);

    /* 2. QUADTREE DESTRUCTIBLE TERRAIN */
    if (dl64_n > 0u || dl32_n > 0u) {
        c16_spr(16, 32);
        for (i = 0; i < dl64_n; i++) {
            int16_t bx = ((int16_t)dl64[i].tx << 3) + shx;
            int16_t by = ((int16_t)dl64[i].ty << 3) + TERRAIN_Y0 + shy;
            c16_drw(bx,      by,      spr_solid_32);
            c16_drw(bx + 32, by,      spr_solid_32);
            c16_drw(bx,      by + 32, spr_solid_32);
            c16_drw(bx + 32, by + 32, spr_solid_32);
        }
        for (i = 0; i < dl32_n; i++) {
            c16_drw(((int16_t)dl32[i].tx << 3) + shx,
                    ((int16_t)dl32[i].ty << 3) + TERRAIN_Y0 + shy,
                    spr_solid_32);
        }
    }
    if (dl16_n > 0u) {
        c16_spr(8, 16);
        for (i = 0; i < dl16_n; i++) {
            c16_drw(((int16_t)dl16[i].tx << 3) + shx,
                    ((int16_t)dl16[i].ty << 3) + TERRAIN_Y0 + shy,
                    spr_solid_16);
        }
    }
    if (dl8_n > 0u) {
        c16_spr(4, 8);
        for (i = 0; i < dl8_n; i++) {
            c16_drw(((int16_t)dl8[i].tx << 3) + shx,
                    ((int16_t)dl8[i].ty << 3) + TERRAIN_Y0 + shy,
                    dl8[i].spr);
        }
    }

    /* 3. Optional Live Quadtree Debug Wireframe Overlay */
    if (qt_overlay) {
        if (dl8_n > 0u) {
            c16_spr(4, 8);
            for (i = 0; i < dl8_n; i++) {
                c16_drw(((int16_t)dl8[i].tx << 3) + shx,
                        ((int16_t)dl8[i].ty << 3) + TERRAIN_Y0 + shy,
                        spr_qt_box8);
            }
        }
        draw_qt_list_wire(dl16, dl16_n, 16, shx, shy, spr_qt_h16, spr_qt_v16);
        draw_qt_list_wire(dl32, dl32_n, 32, shx, shy, spr_qt_h32, spr_qt_v32);
        draw_qt_list_wire(dl64, dl64_n, 64, shx, shy, spr_qt_h64, spr_qt_v64);
    }

    /* 4. Animated Foreground Ocean Water (y = 214..239) */
    c16_spr(32, 10);
    for (i = 0; i < 5u; i++) {
        int16_t bx = (int16_t)(i << 6);
        c16_drw(bx, 220, spr_water_deep);
        c16_drw(bx, 230, spr_water_deep);
    }
    c16_spr(16, 8);
    {
        int16_t wshift = (int16_t)((frame_cnt >> 1) & 31u);
        for (i = 0; i < 11u; i++) {
            c16_drw((int16_t)(i << 5) - wshift, 214, spr_wave_32x8);
        }
    }

    /* 5. Particles */
    c16_spr(2, 4);
    for (i = 0; i < MAX_PARTICLES; i++) {
        Particle *p = &particles[i];
        const uint8_t *spr;
        if (!p->active) continue;
        spr = (p->kind == 0u) ? spr_dot_4x4_wht :
              (p->kind == 1u) ? spr_dot_4x4_org :
              (p->kind == 2u) ? spr_dot_4x4_dirt : spr_dot_4x4_wtr;
        c16_drw((p->x >> FP_SHIFT) - 2 + shx, (p->y >> FP_SHIFT) - 2 + shy, spr);
    }

    /* 6. Active Missiles */
    c16_spr(3, 6);
    for (i = 0; i < MAX_MISSILES; i++) {
        if (missiles[i].active) {
            c16_drw((missiles[i].x >> FP_SHIFT) - 3 + shx,
                    (missiles[i].y >> FP_SHIFT) - 3 + shy,
                    spr_missile_6x6);
        }
    }

    /* 7. Explosion Fireball FX */
    for (i = 0; i < MAX_BLASTS; i++) {
        if (!blasts[i].active) continue;
        if (blasts[i].big && blasts[i].timer > 4u) {
            c16_spr(12, 24);
            c16_drw(blasts[i].x - 12 + shx, blasts[i].y - 12 + shy, spr_blast_24);
        } else {
            c16_spr(8, 16);
            c16_drw(blasts[i].x - 8 + shx, blasts[i].y - 8 + shy, spr_blast_16);
        }
    }

    /* 8. Player Launch Point + Aiming Vector + Parabolic Gravity Preview */
    if (game_state == STATE_AIM) {
        int16_t sim_x = player_x << FP_SHIFT;
        int16_t sim_y = player_y << FP_SHIFT;
        int16_t svx = (cos_a(aim_angle) * LAUNCH_SPEED) >> 7;
        int16_t svy = (sin_a(aim_angle) * LAUNCH_SPEED) >> 7;
        int16_t t;

        c16_spr(3, 6);
        c16_drw(player_x + ((cos_a(aim_angle) * 14) >> 7) - 3,
                player_y + ((sin_a(aim_angle) * 14) >> 7) - 3,
                spr_arrow_6x6);

        c16_spr(2, 4);
        for (t = 1; t <= 42; t++) {
            int16_t px, py;
            svy += GRAVITY_ACC;
            sim_x += svx;
            sim_y += svy;
            px = sim_x >> FP_SHIFT;
            py = sim_y >> FP_SHIFT;
            if (px < 0 || px >= 320 || py >= 216) break;
            if (t >= 3 && py >= TERRAIN_Y0 && qt_is_solid(px, py - TERRAIN_Y0)) {
                c16_drw(px - 2, py - 2, spr_dot_4x4_org);
                break;
            }
            if ((t % 3) == 0) c16_drw(px - 2, py - 2, spr_dot_4x4_yel);
        }
    }

    c16_spr(4, 10);
    c16_drw(player_x - 4, player_y - 5,
            ((frame_cnt & 8u) != 0u || game_state == STATE_AIM) ? spr_cursor_a : spr_cursor_b);

    /* 9. Top HUD Strip (2 DRW cycles) */
    if (hud_dirty) update_hud();
    c16_spr(80, 9);
    c16_drw(0, 0, hud_strip_l);
    c16_drw(160, 0, hud_strip_r);
}

int main(void) {
    c16_pal(game_palette);
    init_trig();
    bake_sprites();

    leaf_pool = (uint8_t *)malloc((size_t)MAX_LEAVES * 32u);
    if (!leaf_pool) return 1;

    generate_map(current_map);
    update_hud();

    for (;;) {
        update_input();
        update_simulation();
        render_frame();
        frame_cnt++;
        c16_vblnk();
    }
    return 0;
}
