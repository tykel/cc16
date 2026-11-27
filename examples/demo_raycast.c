/*
 * LABYRINTH-16 — Real-Time 320x240 3D Textured/Beveled Raycaster for Chip16
 * Written in C99 and compiled with cc16 (-O2).
 *
 * Techniques used to achieve real-time 3D raycasting on the 1 MHz Chip16 VM:
 *   1. Division-free 8.8 fixed-point DDA raycaster across 80 vertical 4px
 *      columns (full 320x240 viewport) using precomputed sin/cos, ray
 *      reciprocal, and wall-height lookup tables.
 *   2. Zero-SMC Vertical Strip Blitter Trick:
 *        Each wall material/shade is baked into a 2x240 strip (rows 0..119
 *        transparent, row 120 dark cap, row 121 specular bevel, rows 122..239
 *        shaded masonry/tech ribs). Setting SPR(2, 120) ONCE lets us draw ANY
 *        wall half-height hh in [1..120] with 1-pixel vertical precision via:
 *          FLIP(0,0); DRW(x,   0, strip + hh*2);   // top half  [120-hh..119]
 *          FLIP(0,1); DRW(x, 120, strip + hh*2);   // bot half  [120..120+hh-1]
 *   3. Distance-shaded perspective ceiling & floor gradient (20 DRW cycles).
 *   4. N/S vs E/W directional shading + horizontal tile-edge mortar seams +
 *      real-time flickering torchlight 24-bit palette modulation (3 themes).
 *   5. Z-buffered 3D billboarding levitating energy crystal in the central
 *      courtyard + live top-left 2D radar minimap with facing indicator.
 *   6. Smooth autonomous flythrough camera with instant interactive FPS
 *      takeover on any controller input + ambient synth audio.
 *
 * Controls (Pad 1):
 *   Up / Down    : Walk forward / backward (with wall-sliding collision)
 *   Left / Right : Turn camera left / right
 *   A            : Cycle palette theme (Dungeon Torch / Cybergrid / Matrix)
 *   B            : Resume autonomous demo flythrough
 *   Start        : Toggle ambient sound
 */

#include <chip16.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

/* -------------------------------------------------------------------------
 * Fixed-point Trig & Reciprocal LUTs
 * ------------------------------------------------------------------------- */

/* 64-entry sine table, amplitude [-127..127] (1.7 fixed point) */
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

/* Interpolated 256-step trig for smooth turning */
static int16_t sin256[256];
static int16_t cos256[256];

/* Ray reciprocal table: inv_ray[v] = (v <= 8) ? 2048 : (16384 / v) */
static uint16_t inv_ray[256];

/* Wall half-height table indexed by (perpDist >> 2) in [0..255] */
static uint8_t wall_hh_lut[256];

static void init_luts(void) {
    uint16_t i;
    for (i = 0; i < 256u; i++) {
        uint16_t idx = i >> 2;
        uint16_t frac = i & 3u;
        int16_t s0 = (int16_t)sin64[idx & 63u];
        int16_t s1 = (int16_t)sin64[(idx + 1u) & 63u];
        sin256[i] = s0 + (((s1 - s0) * (int16_t)frac) >> 2);
    }
    for (i = 0; i < 256u; i++) {
        cos256[i] = sin256[(i + 64u) & 255u];
    }
    for (i = 0; i < 256u; i++) {
        if (i <= 8u) {
            inv_ray[i] = 2048u;
        } else {
            inv_ray[i] = (uint16_t)(16384u / i);
        }
    }
    wall_hh_lut[0] = 120u;
    for (i = 1u; i < 256u; i++) {
        uint16_t hh = (uint16_t)(3400u / i);
        if (hh > 120u) hh = 120u;
        if (hh < 2u)   hh = 2u;
        wall_hh_lut[i] = (uint8_t)hh;
    }
}

/* -------------------------------------------------------------------------
 * 16x16 Labyrinth Map
 *   0 = empty
 *   1 = Stone / Masonry wall
 *   2 = Cyber / Pillar column
 *   3 = Portal / Shrine wall
 * ------------------------------------------------------------------------- */

static const uint8_t world_map[256] = {
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
    1,0,0,0,0,0,2,0,0,2,0,0,0,0,0,1,
    1,0,3,3,0,0,0,0,0,0,0,0,3,3,0,1,
    1,0,3,0,0,0,0,0,0,0,0,0,0,3,0,1,
    1,0,0,0,2,0,0,0,0,0,0,2,0,0,0,1,
    1,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1,
    1,2,0,0,0,0,0,0,0,0,0,0,0,0,2,1,
    1,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1,
    1,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1,
    1,2,0,0,0,0,0,0,0,0,0,0,0,0,2,1,
    1,0,0,0,0,0,0,0,0,0,0,0,0,0,0,1,
    1,0,0,0,2,0,0,0,0,0,0,2,0,0,0,1,
    1,0,3,0,0,0,0,0,0,0,0,0,0,3,0,1,
    1,0,3,3,0,0,0,0,0,0,0,0,3,3,0,1,
    1,0,0,0,0,0,2,0,0,2,0,0,0,0,0,1,
    1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,
};

/* -------------------------------------------------------------------------
 * Dynamic Torchlight / Neon Palette (3 Themes, Chip16 v2.0 canonical RGB order)
 *
 * Palette slots:
 *   0      : Void / transparent in FG
 *   1..3   : Ceiling & floor depth gradient (1=near, 2=mid, 3=horizon)
 *   4..7   : Wall Material 1 (dark -> bright)
 *   8..11  : Wall Material 2 (dark -> bright)
 *   12..14 : Wall Material 3 (dark -> bright)
 *   15     : Pure white / energy crystal core / player radar dot
 * ------------------------------------------------------------------------- */

static uint8_t pal_buf[48];

static inline uint8_t clamp_u8(int16_t v) {
    if (v < 0) return 0;
    if (v > 255) return 255;
    return (uint8_t)v;
}

static inline void set_pal_rgb(uint8_t idx, int16_t r, int16_t g, int16_t b) {
    uint16_t off = (uint16_t)idx * 3u;
    pal_buf[off + 0u] = clamp_u8(r);
    pal_buf[off + 1u] = clamp_u8(g);
    pal_buf[off + 2u] = clamp_u8(b);
}

/* Base RGB values for 3 themes (16 entries x 3 bytes R,G,B) */
static const uint8_t theme_rgb[3][48] = {
    /* Theme 0: Torchlit Dungeon (warm terracotta brick, cold slate pillars, gold shrine) */
    {
         10,   8,  14,  /* 0: void */
         52,  42,  36,  /* 1: floor/ceil near */
         34,  28,  26,  /* 2: floor/ceil mid */
         18,  15,  20,  /* 3: horizon fog */
         76,  32,  26,  /* 4: brick dark */
        122,  52,  38,  /* 5: brick mid-far */
        176,  82,  54,  /* 6: brick mid-near */
        228, 128,  80,  /* 7: brick bright */
         38,  52,  76,  /* 8: pillar dark */
         62,  86, 122,  /* 9: pillar mid-far */
         94, 130, 178,  /* 10: pillar mid-near */
        142, 184, 228,  /* 11: pillar bright */
        132,  82,  20,  /* 12: gold dark */
        196, 138,  34,  /* 13: gold mid */
        250, 210,  78,  /* 14: gold bright */
        255, 255, 245,  /* 15: white crystal core */
    },
    /* Theme 1: Synthwave Cybergrid (magenta walls, cyan pillars, hot amber shrine) */
    {
          8,   4,  18,  /* 0: void */
         40,  18,  68,  /* 1: floor/ceil near */
         24,  12,  46,  /* 2: floor/ceil mid */
         14,   8,  28,  /* 3: horizon fog */
         76,  14,  78,  /* 4: magenta dark */
        128,  24, 132,  /* 5: magenta mid-far */
        186,  40, 188,  /* 6: magenta mid-near */
        242,  92, 238,  /* 7: magenta bright */
         14,  74,  96,  /* 8: cyan dark */
         22, 124, 156,  /* 9: cyan mid-far */
         36, 182, 218,  /* 10: cyan mid-near */
        118, 236, 255,  /* 11: cyan bright */
        138,  56,  18,  /* 12: amber dark */
        214, 108,  30,  /* 13: amber mid */
        255, 192,  74,  /* 14: amber bright */
        255, 255, 255,  /* 15: white */
    },
    /* Theme 2: Emerald Matrix (deep phosphor green walls, teal pillars, lime shrine) */
    {
          2,  10,   6,  /* 0: void */
         14,  46,  24,  /* 1: floor/ceil near */
          8,  30,  16,  /* 2: floor/ceil mid */
          4,  16,  10,  /* 3: horizon fog */
         12,  66,  26,  /* 4: green dark */
         20, 112,  42,  /* 5: green mid-far */
         34, 168,  64,  /* 6: green mid-near */
         90, 230, 112,  /* 7: green bright */
         12,  62,  68,  /* 8: teal dark */
         22, 106, 114,  /* 9: teal mid-far */
         42, 162, 170,  /* 10: teal mid-near */
        114, 224, 228,  /* 11: teal bright */
         92, 120,  16,  /* 12: lime dark */
        152, 200,  28,  /* 13: lime mid */
        216, 252,  92,  /* 14: lime bright */
        240, 255, 240,  /* 15: white */
    },
};

static void update_palette(uint16_t frame, uint8_t theme_id) {
    /* Organic flickering torch / neon pulse */
    int16_t flick = (sin256[(frame * 5u) & 255u] + (sin256[(frame * 13u) & 255u] >> 1)) >> 4;
    const uint8_t *src = theme_rgb[theme_id];
    uint8_t i;
    for (i = 0; i < 16u; i++) {
        int16_t r = (int16_t)src[i * 3u + 0u];
        int16_t g = (int16_t)src[i * 3u + 1u];
        int16_t b = (int16_t)src[i * 3u + 2u];
        if (i >= 4u && i <= 14u) {
            r += flick;
            g += (flick * 3) >> 2;
            b += flick >> 1;
        }
        set_pal_rgb(i, r, g, b);
    }
    c16_pal(pal_buf);
}

/* -------------------------------------------------------------------------
 * Heap-Allocated Pre-Baked Sprites:
 *   1. Ceiling/Floor Perspective Gradient (32x120 = 16x120 = 1,920 bytes)
 *   2. 22 Beveled Textured Wall Strips (2x240 = 480 bytes each = 10,560 bytes)
 *   3. 16x16 Minimap Sprite (32x32 = 16x32 = 512 bytes)
 * ------------------------------------------------------------------------- */

#define STRIP_ROWS  240u
#define STRIP_BYTES 480u
#define NUM_STRIPS  22u

static uint8_t *bg_grad_spr;    /* 16 bytes wide x 120 rows (32x120 px) */
static uint8_t *wall_strips;    /* 22 strips x 480 bytes */
static uint8_t *minimap_spr;    /* 16 bytes wide x 32 rows (32x32 px) */

static void bake_backdrop(void) {
    uint16_t y;
    for (y = 0; y < 120u; y++) {
        /* Smooth dithered perspective gradient from near (y=0) to horizon (y=119) */
        uint8_t c_even, c_odd;
        if (y < 32u) {
            c_even = 1u; c_odd = 1u;
        } else if (y < 48u) {
            c_even = 1u; c_odd = 2u;
        } else if (y < 76u) {
            c_even = 2u; c_odd = 2u;
        } else if (y < 92u) {
            c_even = 2u; c_odd = 3u;
        } else {
            c_even = 3u; c_odd = 3u;
        }
        uint8_t b = (y & 1u) ? (uint8_t)((c_odd << 4) | c_even)
                             : (uint8_t)((c_even << 4) | c_odd);
        uint16_t row_off = y * 16u;
        uint16_t x;
        for (x = 0; x < 16u; x++) {
            bg_grad_spr[row_off + x] = b;
        }
    }
}

/* Shade descriptors for the 11 wall shade levels (colors 4..14):
 * { body_color, darker_trim_color, brighter_bevel_color } */
static const uint8_t shade_spec[11][3] = {
    {  4,  3,  5 }, /* 0: Mat 1 darkest */
    {  5,  4,  6 }, /* 1: Mat 1 mid-far */
    {  6,  5,  7 }, /* 2: Mat 1 mid-near */
    {  7,  6, 15 }, /* 3: Mat 1 brightest */
    {  8,  3,  9 }, /* 4: Mat 2 darkest */
    {  9,  8, 10 }, /* 5: Mat 2 mid-far */
    { 10,  9, 11 }, /* 6: Mat 2 mid-near */
    { 11, 10, 15 }, /* 7: Mat 2 brightest */
    { 12,  3, 13 }, /* 8: Mat 3 dark */
    { 13, 12, 14 }, /* 9: Mat 3 mid */
    { 14, 13, 15 }, /* 10: Mat 3 bright */
};

static void bake_wall_strips(void) {
    uint16_t s;
    for (s = 0; s < 11u; s++) {
        uint8_t body = shade_spec[s][0];
        uint8_t dark = shade_spec[s][1];
        uint8_t lite = shade_spec[s][2];

        uint8_t variant;
        for (variant = 0; variant < 2u; variant++) {
            uint8_t *dst = wall_strips + (s * 2u + variant) * STRIP_BYTES;
            uint16_t r;
            /* Rows 0..119: fully transparent (color 0) */
            for (r = 0; r < 120u; r++) {
                dst[r * 2u + 0u] = 0u;
                dst[r * 2u + 1u] = 0u;
            }
            /* Row 120: dark cap trim right along ceiling/floor edge */
            dst[120u * 2u + 0u] = (uint8_t)((dark << 4) | dark);
            dst[120u * 2u + 1u] = (uint8_t)((dark << 4) | dark);
            /* Row 121: crisp specular bevel highlight */
            dst[121u * 2u + 0u] = (uint8_t)((lite << 4) | lite);
            dst[121u * 2u + 1u] = (uint8_t)((lite << 4) | lite);

            /* Rows 122..239: clean perspective-true vertical shaded walls + seams
             * (no fixed-screen-row horizontal stripes that bow on angled walls!) */
            for (r = 122u; r < 240u; r++) {
                uint8_t c_row = body;
                /* Subtle top/bottom ambient-occlusion bevel right under the cap */
                if (r == 122u || r == 123u) {
                    c_row = body;
                }
                if (variant == 1u) {
                    /* Tile-edge vertical pillar/mortar seam on outer pixel */
                    dst[r * 2u + 0u] = (uint8_t)((dark << 4) | c_row);
                    dst[r * 2u + 1u] = (uint8_t)((c_row << 4) | c_row);
                } else {
                    dst[r * 2u + 0u] = (uint8_t)((c_row << 4) | c_row);
                    dst[r * 2u + 1u] = (uint8_t)((c_row << 4) | c_row);
                }
            }
        }
    }
}

static void bake_minimap(void) {
    uint16_t my, mx;
    for (my = 0; my < 16u; my++) {
        for (mx = 0; mx < 16u; mx++) {
            uint8_t tile = world_map[my * 16u + mx];
            uint8_t col;
            if (tile == 0u)      col = 3u;  /* dark walkable floor */
            else if (tile == 1u) col = 6u;  /* stone wall */
            else if (tile == 2u) col = 10u; /* pillar */
            else                 col = 14u; /* shrine */
            uint8_t px = (uint8_t)((col << 4) | col);
            minimap_spr[(my * 2u + 0u) * 16u + mx] = px;
            minimap_spr[(my * 2u + 1u) * 16u + mx] = px;
        }
    }
}

/* -------------------------------------------------------------------------
 * 3D Billboarding Energy Crystal Sprites (3 Depth Scales) + Radar Dot
 * ------------------------------------------------------------------------- */

static const uint8_t crystal_small[16] = {
    0x0e, 0xe0,
    0xef, 0xfe,
    0xef, 0xfe,
    0xef, 0xfe,
    0xef, 0xfe,
    0x0e, 0xe0,
    0x00, 0x00,
    0x00, 0x00,
};

static const uint8_t crystal_med[64] = {
    0x00, 0x0e, 0xe0, 0x00,
    0x00, 0xef, 0xfe, 0x00,
    0x0e, 0xff, 0xff, 0xe0,
    0x0e, 0xff, 0xff, 0xe0,
    0xef, 0xff, 0xff, 0xfe,
    0xef, 0xff, 0xff, 0xfe,
    0xef, 0xff, 0xff, 0xfe,
    0xef, 0xff, 0xff, 0xfe,
    0x0e, 0xff, 0xff, 0xe0,
    0x0e, 0xff, 0xff, 0xe0,
    0x00, 0xef, 0xfe, 0x00,
    0x00, 0x0e, 0xe0, 0x00,
    0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00,
};

static const uint8_t crystal_large[144] = {
    0x00, 0x00, 0x0e, 0xe0, 0x00, 0x00,
    0x00, 0x00, 0xef, 0xfe, 0x00, 0x00,
    0x00, 0x0e, 0xff, 0xff, 0xe0, 0x00,
    0x00, 0xef, 0xff, 0xff, 0xfe, 0x00,
    0x0e, 0xff, 0xff, 0xff, 0xff, 0xe0,
    0x0e, 0xff, 0xee, 0xee, 0xff, 0xe0,
    0xef, 0xff, 0xef, 0xfe, 0xff, 0xfe,
    0xef, 0xff, 0xff, 0xff, 0xff, 0xfe,
    0xef, 0xff, 0xff, 0xff, 0xff, 0xfe,
    0xef, 0xff, 0xff, 0xff, 0xff, 0xfe,
    0xef, 0xff, 0xff, 0xff, 0xff, 0xfe,
    0xef, 0xff, 0xef, 0xfe, 0xff, 0xfe,
    0x0e, 0xff, 0xee, 0xee, 0xff, 0xe0,
    0x0e, 0xff, 0xff, 0xff, 0xff, 0xe0,
    0x00, 0xef, 0xff, 0xff, 0xfe, 0x00,
    0x00, 0x0e, 0xff, 0xff, 0xe0, 0x00,
    0x00, 0x00, 0xef, 0xfe, 0x00, 0x00,
    0x00, 0x00, 0x0e, 0xe0, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
};

static const uint8_t radar_player_spr[2] = { 0xff, 0xff };
static const uint8_t radar_orb_spr[2]    = { 0xee, 0xee };

/* -------------------------------------------------------------------------
 * Per-Column Z-Buffer & Core DDA Raycaster
 * ------------------------------------------------------------------------- */

#define NUM_RAYS 80u

static uint16_t zbuf[NUM_RAYS];

static void render_3d_view(int16_t px, int16_t py, uint8_t angle, uint16_t frame) {
    /* 1. Draw perspective ceiling & floor gradient (20 DRW cycles total!) */
    c16_spr(16, 120);
    int16_t gx;
    c16_flip(0, 0);
    for (gx = 0; gx < 320; gx += 32) {
        c16_drw(gx, 0, bg_grad_spr);
    }
    c16_flip(0, 1);
    for (gx = 0; gx < 320; gx += 32) {
        c16_drw(gx, 120, bg_grad_spr);
    }

    /* 2. Camera basis vectors (1.7 fixed point) */
    int16_t dirX = cos256[angle];
    int16_t dirY = sin256[angle];
    /* FOV camera plane = ~0.66 * right_vector */
    int16_t planeX = (int16_t)((-dirY * 84) >> 7);
    int16_t planeY = (int16_t)(( dirX * 84) >> 7);

    int16_t startMapX = px >> 8;
    int16_t startMapY = py >> 8;
    uint16_t fracX_neg = (uint16_t)((px >> 2) & 63);
    uint16_t fracX_pos = (uint16_t)(64u - fracX_neg);
    uint16_t fracY_neg = (uint16_t)((py >> 2) & 63);
    uint16_t fracY_pos = (uint16_t)(64u - fracY_neg);

    /* Set SPR(2, 120) ONCE for all 80 vertical wall columns! */
    c16_spr(2, 120);

    uint16_t col;
    for (col = 0; col < NUM_RAYS; col++) {
        int16_t cx = (int16_t)col - 40;
        int16_t rayX = dirX + ((planeX * cx) >> 5);
        int16_t rayY = dirY + ((planeY * cx) >> 5);

        uint16_t absRX = (uint16_t)(rayX < 0 ? -rayX : rayX);
        uint16_t absRY = (uint16_t)(rayY < 0 ? -rayY : rayY);
        if (absRX > 255u) absRX = 255u;
        if (absRY > 255u) absRY = 255u;

        uint16_t deltaX = inv_ray[absRX];
        uint16_t deltaY = inv_ray[absRY];

        int16_t stepX, stepY;
        uint16_t sideDistX, sideDistY;

        if (rayX < 0) {
            stepX = -1;
            sideDistX = (uint16_t)(((deltaX >> 3) * fracX_neg) >> 3);
        } else {
            stepX = 1;
            sideDistX = (uint16_t)(((deltaX >> 3) * fracX_pos) >> 3);
        }

        if (rayY < 0) {
            stepY = -1;
            sideDistY = (uint16_t)(((deltaY >> 3) * fracY_neg) >> 3);
        } else {
            stepY = 1;
            sideDistY = (uint16_t)(((deltaY >> 3) * fracY_pos) >> 3);
        }

        int16_t mapX = startMapX;
        int16_t mapY = startMapY;
        uint8_t tile = 0u;
        uint8_t side = 0u;
        uint8_t steps = 0u;

        /* Core DDA loop (division-free, bounded at 16 steps) */
        while (tile == 0u && steps < 16u) {
            if (sideDistX < sideDistY) {
                sideDistX += deltaX;
                mapX += stepX;
                side = 0u;
            } else {
                sideDistY += deltaY;
                mapY += stepY;
                side = 1u;
            }
            tile = world_map[((uint16_t)mapY << 4) | ((uint16_t)mapX & 15u)];
            steps++;
        }

        uint16_t perpDist;
        if (side == 0u) {
            perpDist = (sideDistX > deltaX) ? (uint16_t)(sideDistX - deltaX) : 8u;
        } else {
            perpDist = (sideDistY > deltaY) ? (uint16_t)(sideDistY - deltaY) : 8u;
        }
        if (perpDist < 16u) perpDist = 16u;
        zbuf[col] = perpDist;

        uint16_t d_idx = perpDist >> 2;
        if (d_idx > 255u) d_idx = 255u;
        uint8_t hh = wall_hh_lut[d_idx];

        /* Horizontal wall texture coordinate u in [0..7] for tile-edge seams */
        int16_t hit_pos;
        uint16_t pd_q = (perpDist > 1020u) ? 255u : (perpDist >> 2);
        if (side == 0u) {
            hit_pos = py + (int16_t)(((int16_t)pd_q * (rayY >> 1)) >> 4);
        } else {
            hit_pos = px + (int16_t)(((int16_t)pd_q * (rayX >> 1)) >> 4);
        }
        uint8_t tex_u = (uint8_t)((hit_pos >> 5) & 7);
        uint8_t variant = (tex_u == 0u) ? 1u : 0u;

        /* Select distance + directional shade index in [0..10] */
        uint8_t dist_level;
        if (d_idx < 44u)      dist_level = 3u;
        else if (d_idx < 80u) dist_level = 2u;
        else if (d_idx < 132u) dist_level = 1u;
        else                  dist_level = 0u;
        if (side == 1u && dist_level > 0u) {
            dist_level--;
        }

        uint8_t shade_idx;
        if (tile == 2u) {
            shade_idx = (uint8_t)(4u + dist_level);
        } else if (tile == 3u) {
            shade_idx = (uint8_t)(8u + ((dist_level > 2u) ? 2u : dist_level));
        } else {
            shade_idx = dist_level;
        }

        uint8_t *strip = wall_strips + ((uint16_t)shade_idx * 2u + variant) * STRIP_BYTES;
        uint8_t *ptr   = strip + (uint16_t)hh * 2u;
        int16_t sx     = (int16_t)(col << 2);

        c16_flip(0, 0);
        c16_drw(sx, 0, ptr);
        c16_flip(0, 1);
        c16_drw(sx, 120, ptr);
    }

    /* 3. Z-Buffered 3D Billboarding Energy Crystal at courtyard center (8.0, 8.0) */
    int16_t cdx = (2048 - px) >> 2;
    int16_t cdy = (2048 - py) >> 2;
    int16_t cam_z = (int16_t)((cdx * dirX + cdy * dirY) >> 7);
    if (cam_z > 24 && cam_z < 520) {
        int16_t cam_x = (int16_t)((-cdx * dirY + cdy * dirX) >> 7);
        /* Match camera plane width (plane = 84/128 -> col_offset = cam_x * 49 / cam_z) */
        int16_t col_off = (int16_t)((cam_x * 49) / cam_z);
        int16_t ccol = 40 + col_off;
        if (ccol >= 2 && ccol < 78) {
            /* Convert cam_z (64/tile) to perpDist scale (128/tile) for exact Z-test */
            uint16_t crystal_dist = (uint16_t)(cam_z << 1);
            if (crystal_dist < zbuf[ccol]) {
                int16_t sx = (int16_t)(ccol << 2);
                int16_t bob = sin256[(frame * 4u) & 255u] >> 4;
                c16_flip(0, 0);
                if (cam_z < 110) {
                    c16_spr(6, 24);
                    c16_drw(sx - 6, 108 + bob, crystal_large);
                } else if (cam_z < 220) {
                    c16_spr(4, 16);
                    c16_drw(sx - 4, 112 + bob, crystal_med);
                } else {
                    c16_spr(2, 8);
                    c16_drw(sx - 2, 116 + (bob >> 1), crystal_small);
                }
            }
        }
    }

    /* 4. Live Corner 2D Radar Minimap */
    c16_flip(0, 0);
    c16_spr(16, 32);
    c16_drw(8, 8, minimap_spr);

    c16_spr(1, 2);
    /* Crystal beacon on radar (8, 8) -> offset (16, 16) */
    if ((frame & 8u) == 0u) {
        c16_drw(8 + 16, 8 + 16, radar_orb_spr);
    }
    /* Player dot + short facing indicator on radar */
    int16_t rx = 8 + (px >> 7);
    int16_t ry = 8 + (py >> 7);
    c16_drw(rx, ry, radar_player_spr);
    c16_drw(rx + (dirX >> 5), ry + (dirY >> 5), radar_orb_spr);
}

/* -------------------------------------------------------------------------
 * Collision & Autonomous Demo Camera
 * ------------------------------------------------------------------------- */

static bool is_open(int16_t x, int16_t y) {
    /* Check a small collision margin around the player */
    int16_t r = 56;
    if (world_map[(((uint16_t)(y - r) >> 8) << 4) | ((uint16_t)(x - r) >> 8)] != 0u) return false;
    if (world_map[(((uint16_t)(y - r) >> 8) << 4) | ((uint16_t)(x + r) >> 8)] != 0u) return false;
    if (world_map[(((uint16_t)(y + r) >> 8) << 4) | ((uint16_t)(x - r) >> 8)] != 0u) return false;
    if (world_map[(((uint16_t)(y + r) >> 8) << 4) | ((uint16_t)(x + r) >> 8)] != 0u) return false;
    return true;
}

/* Smooth circular gallery orbit around the central courtyard & pillars.
 * Uses 16-bit-safe scaling: |127 * 170| = 21,590 < 32,767 (radius ~2.65 tiles). */
static void update_autopilot(uint16_t t, int16_t *px, int16_t *py, uint8_t *angle) {
    uint8_t orbit = (uint8_t)((t >> 1) & 255u);
    *px = 2048 + ((cos256[orbit] * 170) >> 5);
    *py = 2048 + ((sin256[orbit] * 170) >> 5);
    /* Gaze sweeps organically around the central levitating crystal & surrounding pillars */
    int16_t look_sway = 128 + (sin256[t & 255u] >> 3);
    *angle = (uint8_t)(orbit + (uint8_t)look_sway);
}

/* -------------------------------------------------------------------------
 * Ambient Dungeon / Cyber Drone Synth
 * ------------------------------------------------------------------------- */

static const uint16_t drone_notes[8] = {
    110, 131, 147, 131, 98, 110, 165, 147
};

static void init_audio(void) {
    c16_snc(0);
    c16_sng(C16_SNG_AD(4, 5), C16_SNG_VTSR(7, C16_WAVE_TRIANGLE, 4, 4));
    c16_snc(1);
    c16_sng(C16_SNG_AD(0, 1), C16_SNG_VTSR(5, C16_WAVE_NOISE, 0, 1));
}

int main(void) {
    bg_grad_spr = (uint8_t *)malloc(16u * 120u);
    wall_strips = (uint8_t *)malloc(NUM_STRIPS * STRIP_BYTES);
    minimap_spr = (uint8_t *)malloc(16u * 32u);

    init_luts();
    bake_backdrop();
    bake_wall_strips();
    bake_minimap();
    init_audio();

    int16_t px = 2048 + 860;
    int16_t py = 2048;
    uint8_t angle = 128u;
    uint8_t theme_id = 0u;
    bool autopilot = true;
    bool muted = false;
    uint16_t frame = 0u;
    uint16_t auto_t = 0u;
    uint16_t prev_pad = 0u;
    uint8_t step_sound_cd = 0u;

    for (;;) {
        c16_vblnk();

        uint16_t pad = c16_pad1();
        uint16_t pressed = pad & (uint16_t)(~prev_pad);
        prev_pad = pad;

        if (pressed & C16_BTN_A) {
            theme_id = (uint8_t)((theme_id + 1u) % 3u);
        }
        if (pressed & C16_BTN_B) {
            autopilot = true;
        }
        if (pressed & C16_BTN_START) {
            muted = !muted;
            if (muted) c16_snd0();
        }

        if (pad & (C16_BTN_UP | C16_BTN_DOWN | C16_BTN_LEFT | C16_BTN_RIGHT)) {
            autopilot = false;
            if (pad & C16_BTN_LEFT)  angle -= 3u;
            if (pad & C16_BTN_RIGHT) angle += 3u;

            int16_t move = 0;
            if (pad & C16_BTN_UP)   move = 18;
            if (pad & C16_BTN_DOWN) move = -14;
            if (move != 0) {
                int16_t nx = px + ((cos256[angle] * move) >> 7);
                int16_t ny = py + ((sin256[angle] * move) >> 7);
                if (is_open(nx, py)) px = nx;
                if (is_open(px, ny)) py = ny;
                if (!muted && step_sound_cd == 0u) {
                    c16_snc(1);
                    c16_snp(180, 22);
                    step_sound_cd = 14u;
                }
            }
        } else if (autopilot) {
            update_autopilot(auto_t, &px, &py, &angle);
            auto_t++;
            if ((auto_t & 511u) == 511u) {
                theme_id = (uint8_t)((theme_id + 1u) % 3u);
            }
        }

        if (step_sound_cd > 0u) step_sound_cd--;

        /* Subtle atmospheric bass drone pulse every 32 frames */
        if (!muted && (frame & 31u) == 0u) {
            c16_snc(0);
            c16_snp(drone_notes[(frame >> 5) & 7u], 360);
        }

        update_palette(frame, theme_id);
        render_3d_view(px, py, angle, frame);

        frame++;
    }
    return 0;
}
