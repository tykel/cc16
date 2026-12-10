/*
 * DESK-16 (CHIP-OS 16) — Interactive Desktop GUI & Terminal Demo for Chip16 v2.0
 * Written in Practical C99 and compiled with cc16 (-O2).
 *
 * Showcases Chip16 v2.0 Mouse & Keyboard MMIO (0xFFF4..0xFFFD) at 60 FPS:
 *   - Hardware Mouse (0xFFF8..0xFFFD):
 *       * Smooth dynamic pointer (arrow, diagonal/edge resize, paint crosshair)
 *       * Multi-window Z-ordered window manager (click to raise/focus)
 *       * Title-bar drag to move windows anywhere on the 320x240 desktop
 *       * Bottom-right grip & right/bottom edge drag to resize the terminal live
 *       * Minimize [_], Maximize/Restore [+], and Close [X] window buttons
 *       * Scroll wheel support: scrolls terminal history & cycles Paint brush size
 *       * Right-click desktop context menu & taskbar Start menu / window switcher
 *       * Interactive 120x72 4bpp Paint Pad (left-draw, right-erase, color picker)
 *   - Hardware Keyboard (0xFFF4..0xFFF7):
 *       * Full 3-key rollover edge detection + auto-repeat across slots 0..2
 *       * Modifier bitmask (Ctrl / Shift / Alt / Meta) + Caps Lock support
 *       * Complete US QWERTY USB HID Usage Page 0x07 -> ASCII decoding
 *       * Full terminal line editor (Left/Right/Home/End/BS/Del, Up/Down history,
 *         Tab completion, Ctrl+L clear, Ctrl+C cancel, Ctrl+U kill, Alt+Tab switch)
 *       * Live I/O Monitor window displaying raw HID slots, modifiers, mouse & wheel
 *
 * Terminal Commands:
 *   help, clear, about, echo, calc, theme, color, beep, melody, mute,
 *   sys, ls, cat, open, close, paint, iomon, size, move, title,
 *   rand, uptime, matrix, reset
 */

#include <chip16.h>
#include <ctype.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* =========================================================================
 * Constants & Color Indices
 * ========================================================================= */
#define SCREEN_W      320
#define SCREEN_H      240
#define TASKBAR_H     18
#define DESK_H        (SCREEN_H - TASKBAR_H) /* 222 */
#define TITLE_H       12

/* Palette slots (0 is always desktop BG via c16_bgc(0) and transparent in FG) */
#define COL_BG        0u
#define COL_BLACK     1u
#define COL_TERM_BG   2u
#define COL_FACE      3u
#define COL_DARK      4u
#define COL_LIGHT     5u
#define COL_TITLE_ACT 6u
#define COL_TITLE_INA 7u
#define COL_CYAN      8u
#define COL_GREEN     9u
#define COL_YELLOW    10u
#define COL_RED       11u
#define COL_ORANGE    12u
#define COL_PURPLE    13u
#define COL_MUTED     14u
#define COL_WHITE     15u

/* Pre-baked 6x8 glyph cache color slots (6 * 94 * 24 = 13,536 bytes) */
#define TC_WHITE      0u
#define TC_GREEN      1u
#define TC_CYAN       2u
#define TC_YELLOW     3u
#define TC_RED        4u
#define TC_DARK       5u
#define TC_COUNT      6u

static const uint8_t tc_to_pal[TC_COUNT] = {
    COL_WHITE, COL_GREEN, COL_CYAN, COL_YELLOW, COL_RED, COL_BLACK
};

/* =========================================================================
 * 4 Built-in Desktop Themes (canonical Chip16 v2.0 R, G, B byte order)
 * ========================================================================= */
#define NUM_THEMES 4u

static const char *const theme_names[NUM_THEMES] = {
    "teal", "slate", "amber", "vapor"
};

static const uint8_t themes[NUM_THEMES][48] = {
    /* 0: Classic Teal Workstation */
    {
        /* 0: BG Teal      */ 0x1A, 0x5B, 0x6E,
        /* 1: Black/Shadow */ 0x10, 0x14, 0x1C,
        /* 2: Term BG      */ 0x14, 0x1C, 0x26,
        /* 3: Win Face     */ 0xC6, 0xCC, 0xD4,
        /* 4: Bevel Dark   */ 0x74, 0x7E, 0x8E,
        /* 5: Bevel Light  */ 0xEE, 0xF2, 0xF6,
        /* 6: Title Active */ 0x22, 0x56, 0xA8,
        /* 7: Title Inact  */ 0x62, 0x6E, 0x80,
        /* 8: Cyan         */ 0x4C, 0xDC, 0xEC,
        /* 9: Green        */ 0x58, 0xE2, 0x72,
        /* 10: Yellow      */ 0xF8, 0xD6, 0x4E,
        /* 11: Red         */ 0xE4, 0x48, 0x4A,
        /* 12: Orange      */ 0xF2, 0x8E, 0x3C,
        /* 13: Purple      */ 0xB8, 0x78, 0xEC,
        /* 14: Muted       */ 0x8C, 0x98, 0xAA,
        /* 15: White       */ 0xFF, 0xFF, 0xFF
    },
    /* 1: Midnight Slate */
    {
        /* 0: BG Midnight  */ 0x1B, 0x22, 0x34,
        /* 1: Black/Shadow */ 0x0A, 0x0D, 0x14,
        /* 2: Term BG      */ 0x10, 0x14, 0x1E,
        /* 3: Win Face     */ 0xA8, 0xB2, 0xC4,
        /* 4: Bevel Dark   */ 0x56, 0x60, 0x76,
        /* 5: Bevel Light  */ 0xD8, 0xE0, 0xEE,
        /* 6: Title Active */ 0x36, 0x6C, 0xC8,
        /* 7: Title Inact  */ 0x48, 0x52, 0x66,
        /* 8: Cyan         */ 0x56, 0xD4, 0xFF,
        /* 9: Green        */ 0x62, 0xE8, 0x84,
        /* 10: Yellow      */ 0xFF, 0xDC, 0x62,
        /* 11: Red         */ 0xF2, 0x58, 0x64,
        /* 12: Orange      */ 0xFF, 0x9C, 0x4C,
        /* 13: Purple      */ 0xC6, 0x8A, 0xFF,
        /* 14: Muted       */ 0x7C, 0x88, 0x9E,
        /* 15: White       */ 0xFF, 0xFF, 0xFF
    },
    /* 2: Retro Amber CRT */
    {
        /* 0: BG Umber     */ 0x38, 0x2A, 0x1C,
        /* 1: Black/Shadow */ 0x14, 0x0E, 0x08,
        /* 2: Term BG      */ 0x1C, 0x14, 0x0A,
        /* 3: Win Face     */ 0xD2, 0xC4, 0xA8,
        /* 4: Bevel Dark   */ 0x80, 0x72, 0x5A,
        /* 5: Bevel Light  */ 0xF2, 0xE8, 0xD4,
        /* 6: Title Active */ 0xA8, 0x58, 0x18,
        /* 7: Title Inact  */ 0x78, 0x68, 0x52,
        /* 8: Cyan -> Gold */ 0xFF, 0xC8, 0x58,
        /* 9: Green->Amber */ 0xF8, 0xA8, 0x30,
        /* 10: Yellow      */ 0xFF, 0xE8, 0x78,
        /* 11: Red         */ 0xD8, 0x44, 0x32,
        /* 12: Orange      */ 0xF0, 0x7C, 0x24,
        /* 13: Purple      */ 0xC4, 0x68, 0x9C,
        /* 14: Muted       */ 0x9C, 0x8C, 0x72,
        /* 15: White       */ 0xFF, 0xF8, 0xE6
    },
    /* 3: Synthwave Vapor */
    {
        /* 0: BG Dusk      */ 0x2A, 0x1A, 0x48,
        /* 1: Black/Shadow */ 0x12, 0x0A, 0x20,
        /* 2: Term BG      */ 0x16, 0x0E, 0x2A,
        /* 3: Win Face     */ 0xC4, 0xBC, 0xD8,
        /* 4: Bevel Dark   */ 0x6C, 0x5E, 0x8A,
        /* 5: Bevel Light  */ 0xEC, 0xE6, 0xFA,
        /* 6: Title Active */ 0xA8, 0x28, 0x84,
        /* 7: Title Inact  */ 0x5A, 0x4A, 0x78,
        /* 8: Cyan         */ 0x38, 0xF0, 0xF8,
        /* 9: Green        */ 0x58, 0xF2, 0xA4,
        /* 10: Yellow      */ 0xFF, 0xE2, 0x58,
        /* 11: Red / Pink  */ 0xFF, 0x44, 0x88,
        /* 12: Orange      */ 0xFF, 0x88, 0x48,
        /* 13: Purple      */ 0xD0, 0x78, 0xFF,
        /* 14: Muted       */ 0x8E, 0x80, 0xAC,
        /* 15: White       */ 0xFF, 0xFF, 0xFF
    }
};

/* =========================================================================
 * 5x7 ASCII Font Bitmaps (ASCII 33 '!' .. 126 '~', 94 chars x 7 rows)
 * Bit 4 = leftmost pixel .. Bit 0 = rightmost pixel.
 * ========================================================================= */
#define FONT_FIRST 33u
#define FONT_LAST  126u
#define FONT_COUNT 94u

static const uint8_t font5x7[FONT_COUNT][7] = {
    /* 33 '!' */ {0x04,0x04,0x04,0x04,0x04,0x00,0x04},
    /* 34 '"' */ {0x0A,0x0A,0x0A,0x00,0x00,0x00,0x00},
    /* 35 '#' */ {0x0A,0x0A,0x1F,0x0A,0x1F,0x0A,0x0A},
    /* 36 '$' */ {0x04,0x0F,0x14,0x0E,0x05,0x1E,0x04},
    /* 37 '%' */ {0x18,0x19,0x02,0x04,0x08,0x13,0x03},
    /* 38 '&' */ {0x0C,0x12,0x14,0x08,0x15,0x12,0x0D},
    /* 39 ''' */ {0x04,0x04,0x08,0x00,0x00,0x00,0x00},
    /* 40 '(' */ {0x02,0x04,0x08,0x08,0x08,0x04,0x02},
    /* 41 ')' */ {0x08,0x04,0x02,0x02,0x02,0x04,0x08},
    /* 42 '*' */ {0x00,0x04,0x15,0x0E,0x15,0x04,0x00},
    /* 43 '+' */ {0x00,0x04,0x04,0x1F,0x04,0x04,0x00},
    /* 44 ',' */ {0x00,0x00,0x00,0x00,0x04,0x04,0x08},
    /* 45 '-' */ {0x00,0x00,0x00,0x1F,0x00,0x00,0x00},
    /* 46 '.' */ {0x00,0x00,0x00,0x00,0x00,0x0C,0x0C},
    /* 47 '/' */ {0x00,0x01,0x02,0x04,0x08,0x10,0x00},
    /* 48 '0' */ {0x0E,0x11,0x13,0x15,0x19,0x11,0x0E},
    /* 49 '1' */ {0x04,0x0C,0x04,0x04,0x04,0x04,0x0E},
    /* 50 '2' */ {0x0E,0x11,0x01,0x02,0x04,0x08,0x1F},
    /* 51 '3' */ {0x1F,0x02,0x04,0x02,0x01,0x11,0x0E},
    /* 52 '4' */ {0x02,0x06,0x0A,0x12,0x1F,0x02,0x02},
    /* 53 '5' */ {0x1F,0x10,0x1E,0x01,0x01,0x11,0x0E},
    /* 54 '6' */ {0x06,0x08,0x10,0x1E,0x11,0x11,0x0E},
    /* 55 '7' */ {0x1F,0x01,0x02,0x04,0x08,0x08,0x08},
    /* 56 '8' */ {0x0E,0x11,0x11,0x0E,0x11,0x11,0x0E},
    /* 57 '9' */ {0x0E,0x11,0x11,0x0F,0x01,0x02,0x0C},
    /* 58 ':' */ {0x00,0x0C,0x0C,0x00,0x0C,0x0C,0x00},
    /* 59 ';' */ {0x00,0x04,0x04,0x00,0x04,0x04,0x08},
    /* 60 '<' */ {0x02,0x04,0x08,0x10,0x08,0x04,0x02},
    /* 61 '=' */ {0x00,0x00,0x1F,0x00,0x1F,0x00,0x00},
    /* 62 '>' */ {0x08,0x04,0x02,0x01,0x02,0x04,0x08},
    /* 63 '?' */ {0x0E,0x11,0x01,0x02,0x04,0x00,0x04},
    /* 64 '@' */ {0x0E,0x11,0x01,0x0D,0x15,0x15,0x0E},
    /* 65 'A' */ {0x0E,0x11,0x11,0x1F,0x11,0x11,0x11},
    /* 66 'B' */ {0x1E,0x11,0x11,0x1E,0x11,0x11,0x1E},
    /* 67 'C' */ {0x0E,0x11,0x10,0x10,0x10,0x11,0x0E},
    /* 68 'D' */ {0x1C,0x12,0x11,0x11,0x11,0x12,0x1C},
    /* 69 'E' */ {0x1F,0x10,0x10,0x1E,0x10,0x10,0x1F},
    /* 70 'F' */ {0x1F,0x10,0x10,0x1E,0x10,0x10,0x10},
    /* 71 'G' */ {0x0E,0x11,0x10,0x17,0x11,0x11,0x0F},
    /* 72 'H' */ {0x11,0x11,0x11,0x1F,0x11,0x11,0x11},
    /* 73 'I' */ {0x0E,0x04,0x04,0x04,0x04,0x04,0x0E},
    /* 74 'J' */ {0x07,0x02,0x02,0x02,0x02,0x12,0x0C},
    /* 75 'K' */ {0x11,0x12,0x14,0x18,0x14,0x12,0x11},
    /* 76 'L' */ {0x10,0x10,0x10,0x10,0x10,0x10,0x1F},
    /* 77 'M' */ {0x11,0x1B,0x15,0x15,0x11,0x11,0x11},
    /* 78 'N' */ {0x11,0x11,0x19,0x15,0x13,0x11,0x11},
    /* 79 'O' */ {0x0E,0x11,0x11,0x11,0x11,0x11,0x0E},
    /* 80 'P' */ {0x1E,0x11,0x11,0x1E,0x10,0x10,0x10},
    /* 81 'Q' */ {0x0E,0x11,0x11,0x11,0x15,0x12,0x0D},
    /* 82 'R' */ {0x1E,0x11,0x11,0x1E,0x14,0x12,0x11},
    /* 83 'S' */ {0x0F,0x10,0x10,0x0E,0x01,0x01,0x1E},
    /* 84 'T' */ {0x1F,0x04,0x04,0x04,0x04,0x04,0x04},
    /* 85 'U' */ {0x11,0x11,0x11,0x11,0x11,0x11,0x0E},
    /* 86 'V' */ {0x11,0x11,0x11,0x11,0x11,0x0A,0x04},
    /* 87 'W' */ {0x11,0x11,0x11,0x15,0x15,0x1B,0x11},
    /* 88 'X' */ {0x11,0x11,0x0A,0x04,0x0A,0x11,0x11},
    /* 89 'Y' */ {0x11,0x11,0x0A,0x04,0x04,0x04,0x04},
    /* 90 'Z' */ {0x1F,0x01,0x02,0x04,0x08,0x10,0x1F},
    /* 91 '[' */ {0x0E,0x08,0x08,0x08,0x08,0x08,0x0E},
    /* 92 '\' */ {0x00,0x10,0x08,0x04,0x02,0x01,0x00},
    /* 93 ']' */ {0x0E,0x02,0x02,0x02,0x02,0x02,0x0E},
    /* 94 '^' */ {0x04,0x0A,0x11,0x00,0x00,0x00,0x00},
    /* 95 '_' */ {0x00,0x00,0x00,0x00,0x00,0x00,0x1F},
    /* 96 '`' */ {0x08,0x04,0x02,0x00,0x00,0x00,0x00},
    /* 97 'a' */ {0x00,0x00,0x0E,0x01,0x0F,0x11,0x0F},
    /* 98 'b' */ {0x10,0x10,0x16,0x19,0x11,0x11,0x1E},
    /* 99 'c' */ {0x00,0x00,0x0E,0x10,0x10,0x11,0x0E},
    /* 100 'd'*/ {0x01,0x01,0x0D,0x13,0x11,0x11,0x0F},
    /* 101 'e'*/ {0x00,0x00,0x0E,0x11,0x1F,0x10,0x0E},
    /* 102 'f'*/ {0x06,0x09,0x08,0x1C,0x08,0x08,0x08},
    /* 103 'g'*/ {0x00,0x0F,0x11,0x11,0x0F,0x01,0x0E},
    /* 104 'h'*/ {0x10,0x10,0x16,0x19,0x11,0x11,0x11},
    /* 105 'i'*/ {0x04,0x00,0x0C,0x04,0x04,0x04,0x0E},
    /* 106 'j'*/ {0x02,0x00,0x06,0x02,0x02,0x12,0x0C},
    /* 107 'k'*/ {0x10,0x10,0x12,0x14,0x18,0x14,0x12},
    /* 108 'l'*/ {0x0C,0x04,0x04,0x04,0x04,0x04,0x0E},
    /* 109 'm'*/ {0x00,0x00,0x1A,0x15,0x15,0x11,0x11},
    /* 110 'n'*/ {0x00,0x00,0x16,0x19,0x11,0x11,0x11},
    /* 111 'o'*/ {0x00,0x00,0x0E,0x11,0x11,0x11,0x0E},
    /* 112 'p'*/ {0x00,0x00,0x1E,0x11,0x1E,0x10,0x10},
    /* 113 'q'*/ {0x00,0x00,0x0F,0x11,0x0F,0x01,0x01},
    /* 114 'r'*/ {0x00,0x00,0x16,0x19,0x10,0x10,0x10},
    /* 115 's'*/ {0x00,0x00,0x0E,0x10,0x0E,0x01,0x1E},
    /* 116 't'*/ {0x08,0x08,0x1C,0x08,0x08,0x09,0x06},
    /* 117 'u'*/ {0x00,0x00,0x11,0x11,0x11,0x13,0x0D},
    /* 118 'v'*/ {0x00,0x00,0x11,0x11,0x11,0x0A,0x04},
    /* 119 'w'*/ {0x00,0x00,0x11,0x11,0x15,0x15,0x0A},
    /* 120 'x'*/ {0x00,0x00,0x11,0x0A,0x04,0x0A,0x11},
    /* 121 'y'*/ {0x00,0x00,0x11,0x11,0x0F,0x01,0x0E},
    /* 122 'z'*/ {0x00,0x00,0x1F,0x02,0x04,0x08,0x1F},
    /* 123 '{'*/ {0x02,0x04,0x04,0x08,0x04,0x04,0x02},
    /* 124 '|'*/ {0x04,0x04,0x04,0x04,0x04,0x04,0x04},
    /* 125 '}'*/ {0x08,0x04,0x04,0x02,0x04,0x04,0x08},
    /* 126 '~'*/ {0x00,0x00,0x08,0x15,0x02,0x00,0x00}
};

/* Pre-baked 4bpp 6x8 glyphs: [color_slot][(ch - 32) * 24] (0 = blank space!) */
#define FONT_CACHE_N (FONT_COUNT + 1u) /* 95 entries: 0x20 (' ') .. 0x7E ('~') */
static uint8_t glyph_cache[TC_COUNT][FONT_CACHE_N * 24u];

/* 1px-wide vertical line strips (1 byte x 64 rows, high nibble = color, low = 0) */
static uint8_t vline_spr[16][64];

static void bake_gfx_tables(void) {
    uint16_t c, g, r;

    /* Bake 1px vertical strips for all 16 palette colors */
    for (c = 0; c < 16u; c++) {
        uint8_t b = (uint8_t)(c << 4);
        for (r = 0; r < 64u; r++) {
            vline_spr[c][r] = b;
        }
    }

    /* Bake 6x8 4bpp glyphs for each text color slot (slot 0 = space = all 0) */
    for (c = 0; c < TC_COUNT; c++) {
        uint8_t col = tc_to_pal[c];
        uint8_t hi = (uint8_t)(col << 4);
        uint8_t *dst = glyph_cache[c];
        memset(dst, 0, 24u); /* glyph 0 (' ') is transparent */
        for (g = 0; g < FONT_COUNT; g++) {
            uint8_t *gd = dst + (g + 1u) * 24u;
            for (r = 0; r < 7u; r++) {
                uint8_t bits = font5x7[g][r];
                uint8_t b0 = (uint8_t)(((bits & 0x10u) ? hi : 0u) | ((bits & 0x08u) ? col : 0u));
                uint8_t b1 = (uint8_t)(((bits & 0x04u) ? hi : 0u) | ((bits & 0x02u) ? col : 0u));
                uint8_t b2 = (uint8_t)((bits & 0x01u) ? hi : 0u);
                gd[r * 3u + 0u] = b0;
                gd[r * 3u + 1u] = b1;
                gd[r * 3u + 2u] = b2;
            }
            /* Row 7 is blank spacing */
            gd[21] = 0u;
            gd[22] = 0u;
            gd[23] = 0u;
        }
    }
}

/* =========================================================================
 * Low-Level 2D Primitives & Fast Zero-snprintf Formatters
 * ========================================================================= */
static const char hex_digits[16] = "0123456789ABCDEF";

static char *fmt_u16(char *dst, uint16_t v) {
    char tmp[6];
    uint16_t n = 0u;
    if (v == 0u) { *dst++ = '0'; return dst; }
    while (v > 0u) {
        tmp[n++] = (char)('0' + (v % 10u));
        v /= 10u;
    }
    while (n > 0u) *dst++ = tmp[--n];
    return dst;
}

static char *fmt_u2(char *dst, uint16_t v) {
    *dst++ = (char)('0' + (v / 10u) % 10u);
    *dst++ = (char)('0' + (v % 10u));
    return dst;
}

static char *fmt_u3_pad(char *dst, uint16_t v) {
    uint16_t d2 = v / 100u;
    uint16_t rem = v % 100u;
    uint16_t d1 = rem / 10u;
    uint16_t d0 = rem % 10u;
    *dst++ = d2 ? (char)('0' + d2) : ' ';
    *dst++ = (d2 || d1) ? (char)('0' + d1) : ' ';
    *dst++ = (char)('0' + d0);
    return dst;
}

static void draw_vline(int16_t x, int16_t y, int16_t h, uint8_t col) {
    const uint8_t *spr = vline_spr[col & 0x0Fu];
    if (h <= 0 || x < 0 || x >= SCREEN_W) return;
    while (h > 0) {
        int16_t chunk = (h > 64) ? 64 : h;
        c16_spr(1, (uint8_t)chunk);
        c16_drw(x, y, spr);
        y += chunk;
        h -= chunk;
    }
}

static void draw_hline(int16_t x, int16_t y, int16_t w, uint8_t col) {
    if (w <= 0 || y < 0 || y >= SCREEN_H) return;
    if (w >= 2) {
        c16_spr((uint8_t)((uint16_t)w >> 1), 1);
        c16_rect(x, y, col);
    }
    if ((uint16_t)w & 1u) {
        c16_spr(1, 1);
        c16_drw(x + w - 1, y, vline_spr[col & 0x0Fu]);
    }
}

static void fill_rect(int16_t x, int16_t y, int16_t w, int16_t h, uint8_t col) {
    if (w <= 0 || h <= 0) return;
    if (w >= 2) {
        c16_spr((uint8_t)((uint16_t)w >> 1), (uint8_t)h);
        c16_rect(x, y, col);
    }
    if ((uint16_t)w & 1u) {
        draw_vline(x + w - 1, y, h, col);
    }
}

/* Raised (sunken=0) or sunken (sunken=1) classic 3D beveled box (even w >= 2) */
static void draw_bevel_box(int16_t x, int16_t y, int16_t w, int16_t h,
                           uint8_t fill_col, bool sunken) {
    uint8_t tl = sunken ? COL_DARK : COL_LIGHT;
    uint8_t br = sunken ? COL_LIGHT : COL_DARK;
    uint8_t wb = (uint8_t)((uint16_t)w >> 1);
    c16_spr(wb, (uint8_t)h);
    c16_rect(x, y, fill_col);
    c16_spr(wb, 1);
    c16_rect(x, y, tl);
    c16_rect(x, y + h - 1, br);
    if (h <= 64) {
        c16_spr(1, (uint8_t)h);
        c16_drw(x, y, vline_spr[tl]);
        c16_drw(x + w - 1, y, vline_spr[br]);
    } else {
        draw_vline(x, y, h, tl);
        draw_vline(x + w - 1, y, h, br);
    }
}

/* Ultra-hot 4x unrolled fixed-length text renderer: ~6 cycles/char! */
static void draw_text_len(int16_t x, int16_t y, const char *s, uint16_t len, uint8_t tc) {
    const uint8_t *base = glyph_cache[tc] - (32u * 24u);
    const uint8_t *p = (const uint8_t *)s;
    c16_spr(3, 8);
    while (len >= 4u) {
        c16_drw(x, y, base + (uint16_t)p[0] * 24u);
        x += 6;
        c16_drw(x, y, base + (uint16_t)p[1] * 24u);
        x += 6;
        c16_drw(x, y, base + (uint16_t)p[2] * 24u);
        x += 6;
        c16_drw(x, y, base + (uint16_t)p[3] * 24u);
        x += 6;
        p += 4;
        len -= 4u;
    }
    while (len > 0u) {
        c16_drw(x, y, base + (uint16_t)(*p++) * 24u);
        x += 6;
        len--;
    }
}

/* Hot null-terminated text renderer with max_chars cap */
static void draw_text_n(int16_t x, int16_t y, const char *s, uint16_t max_chars, uint8_t tc) {
    uint16_t len = 0u;
    while (len < max_chars && s[len] != '\0') len++;
    if (len > 0u) draw_text_len(x, y, s, len, tc);
}

static void draw_text(int16_t x, int16_t y, const char *s, uint8_t tc) {
    const uint8_t *base = glyph_cache[tc] - (32u * 24u);
    const uint8_t *p = (const uint8_t *)s;
    c16_spr(3, 8);
    for (;;) {
        uint16_t ch = *p++;
        if (ch == 0u) break;
        c16_drw(x, y, base + ch * 24u);
        x += 6;
    }
}

static void draw_char(int16_t x, int16_t y, char c, uint8_t tc) {
    uint16_t ch = (uint8_t)c;
    if (ch >= 32u && ch <= FONT_LAST) {
        c16_spr(3, 8);
        c16_drw(x, y, glyph_cache[tc] + (uint16_t)((ch - 32u) * 24u));
    }
}

/* =========================================================================
 * Custom Hardware Mouse Cursors (8x12 -> 4 bytes x 12 rows = 48 bytes)
 * ========================================================================= */
#define CUR_ARROW    0u
#define CUR_RESIZE   1u
#define CUR_CROSS    2u

/* 1=black outline, F=white fill, 0=transparent */
static const uint8_t cursor_arrow[48] = {
    0x10, 0x00, 0x00, 0x00,
    0x11, 0x00, 0x00, 0x00,
    0x1F, 0x10, 0x00, 0x00,
    0x1F, 0xF1, 0x00, 0x00,
    0x1F, 0xFF, 0x10, 0x00,
    0x1F, 0xFF, 0xF1, 0x00,
    0x1F, 0xFF, 0xFF, 0x10,
    0x1F, 0xFF, 0xF1, 0x00,
    0x1F, 0xF1, 0x10, 0x00,
    0x11, 0x1F, 0x10, 0x00,
    0x00, 0x01, 0xF1, 0x00,
    0x00, 0x00, 0x11, 0x00
};

/* Diagonal NW-SE double-headed resize arrow (8x8 -> 4 bytes x 8 rows) */
static const uint8_t cursor_resize[32] = {
    0x11, 0x11, 0x00, 0x00,
    0x1F, 0xF1, 0x00, 0x00,
    0x1F, 0x10, 0x00, 0x00,
    0x11, 0xF1, 0x00, 0x00,
    0x00, 0x1F, 0x11, 0x00,
    0x00, 0x01, 0xF1, 0x00,
    0x00, 0x1F, 0xF1, 0x00,
    0x00, 0x11, 0x11, 0x00
};

/* Precision 8x8 crosshair for Paint canvas (hotspot at +3,+3) */
static const uint8_t cursor_cross[32] = {
    0x00, 0x01, 0x00, 0x00,
    0x00, 0x0F, 0x00, 0x00,
    0x00, 0x01, 0x00, 0x00,
    0x1F, 0x10, 0x1F, 0x10,
    0x00, 0x01, 0x00, 0x00,
    0x00, 0x0F, 0x00, 0x00,
    0x00, 0x01, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00
};

/* =========================================================================
 * Desktop Icon Sprites (16x16 -> 8 bytes x 16 rows = 128 bytes each)
 * ========================================================================= */
/* Terminal icon: dark CRT monitor with green >_ prompt */
static const uint8_t icon_term[128] = {
    0x01,0x11,0x11,0x11,0x11,0x11,0x11,0x10,
    0x15,0x55,0x55,0x55,0x55,0x55,0x55,0x31,
    0x15,0x22,0x22,0x22,0x22,0x22,0x22,0x41,
    0x15,0x22,0x22,0x22,0x22,0x22,0x22,0x41,
    0x15,0x29,0x22,0x22,0x22,0x22,0x22,0x41,
    0x15,0x22,0x92,0x22,0x22,0x22,0x22,0x41,
    0x15,0x22,0x29,0x22,0x22,0x22,0x22,0x41,
    0x15,0x22,0x92,0x22,0x22,0x22,0x22,0x41,
    0x15,0x29,0x22,0x88,0x88,0x22,0x22,0x41,
    0x15,0x22,0x22,0x22,0x22,0x22,0x22,0x41,
    0x15,0x22,0x22,0x22,0x22,0x22,0x22,0x41,
    0x13,0x44,0x44,0x44,0x44,0x44,0x44,0x41,
    0x01,0x11,0x11,0x11,0x11,0x11,0x11,0x10,
    0x00,0x00,0x01,0x33,0x44,0x10,0x00,0x00,
    0x00,0x01,0x55,0x33,0x33,0x44,0x10,0x00,
    0x00,0x01,0x11,0x11,0x11,0x11,0x10,0x00
};

/* Paint icon: white easel/canvas with colorful strokes */
static const uint8_t icon_paint[128] = {
    0x01,0x11,0x11,0x11,0x11,0x11,0x11,0x10,
    0x1F,0xFF,0xFF,0xFF,0xFF,0xFF,0xFF,0xF1,
    0x1F,0xBB,0xBB,0xFF,0x88,0x88,0x8F,0xF1,
    0x1F,0xBB,0xBB,0xFF,0x88,0x88,0x8F,0xF1,
    0x1F,0xFF,0xFF,0xAA,0xAA,0xFF,0xFF,0xF1,
    0x1F,0x99,0x9F,0xAA,0xAA,0xFD,0xDF,0xF1,
    0x1F,0x99,0x99,0xFF,0xFF,0xDD,0xDF,0xF1,
    0x1F,0xFF,0x99,0x9F,0xFF,0xDD,0xDF,0xF1,
    0x1F,0xCC,0xFF,0xFF,0xFF,0xFF,0xFF,0xF1,
    0x1F,0xCC,0xCF,0xFF,0xF1,0x1F,0xFF,0xF1,
    0x1F,0xFF,0xFF,0xFF,0x1C,0xC1,0xFF,0xF1,
    0x1F,0xFF,0xFF,0xF1,0xCC,0x1F,0xFF,0xF1,
    0x1F,0xFF,0xFF,0x1B,0xB1,0xFF,0xFF,0xF1,
    0x1F,0xFF,0xF1,0xBB,0x1F,0xFF,0xFF,0xF1,
    0x1F,0xFF,0xFF,0x11,0xFF,0xFF,0xFF,0xF1,
    0x01,0x11,0x11,0x11,0x11,0x11,0x11,0x10
};

/* IO-Monitor icon: retro microchip / mouse+keys */
static const uint8_t icon_iomon[128] = {
    0x00,0x01,0x01,0x01,0x01,0x01,0x01,0x00,
    0x00,0x11,0x11,0x11,0x11,0x11,0x11,0x00,
    0x01,0x44,0x44,0x44,0x44,0x44,0x44,0x10,
    0x11,0x42,0x22,0x22,0x22,0x22,0x24,0x11,
    0x01,0x42,0x88,0x82,0xAA,0xA2,0x24,0x10,
    0x11,0x42,0x82,0x82,0xA2,0xA2,0x24,0x11,
    0x01,0x42,0x88,0x82,0xAA,0xA2,0x24,0x10,
    0x11,0x42,0x22,0x22,0x22,0x22,0x24,0x11,
    0x01,0x42,0x99,0x99,0x99,0x92,0x24,0x10,
    0x11,0x42,0x22,0x22,0x22,0x22,0x24,0x11,
    0x01,0x42,0xBB,0x28,0x82,0x99,0x24,0x10,
    0x11,0x42,0x22,0x22,0x22,0x22,0x24,0x11,
    0x01,0x44,0x44,0x44,0x44,0x44,0x44,0x10,
    0x00,0x11,0x11,0x11,0x11,0x11,0x11,0x00,
    0x00,0x01,0x01,0x01,0x01,0x01,0x01,0x00,
    0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00
};

/* Theme icon: 4-quadrant color swatches */
static const uint8_t icon_theme[128] = {
    0x00,0x11,0x11,0x11,0x11,0x11,0x11,0x00,
    0x01,0x66,0x66,0x61,0x18,0x88,0x88,0x10,
    0x16,0x66,0x66,0x61,0x18,0x88,0x88,0x81,
    0x16,0x66,0x66,0x61,0x18,0x88,0x88,0x81,
    0x16,0x66,0x66,0x61,0x18,0x88,0x88,0x81,
    0x16,0x66,0x66,0x61,0x18,0x88,0x88,0x81,
    0x16,0x66,0x66,0x61,0x18,0x88,0x88,0x81,
    0x11,0x11,0x11,0x11,0x11,0x11,0x11,0x11,
    0x11,0x11,0x11,0x11,0x11,0x11,0x11,0x11,
    0x1A,0xAA,0xAA,0xA1,0x1B,0xBB,0xBB,0xB1,
    0x1A,0xAA,0xAA,0xA1,0x1B,0xBB,0xBB,0xB1,
    0x1A,0xAA,0xAA,0xA1,0x1B,0xBB,0xBB,0xB1,
    0x1A,0xAA,0xAA,0xA1,0x1B,0xBB,0xBB,0xB1,
    0x1A,0xAA,0xAA,0xA1,0x1B,0xBB,0xBB,0xB1,
    0x01,0xAA,0xAA,0xA1,0x1B,0xBB,0xBB,0x10,
    0x00,0x11,0x11,0x11,0x11,0x11,0x11,0x00
};

/* =========================================================================
 * Audio Helper
 * ========================================================================= */
static bool g_muted = false;

static void play_sfx(uint16_t freq, uint16_t ms, uint8_t wave, uint8_t vol) {
    if (g_muted) return;
    c16_snc(0);
    c16_sng(C16_SNG_AD(0, 2), C16_SNG_VTSR(vol, wave, 6, 2));
    c16_snp(freq, ms);
}

static void play_click(void) {
    play_sfx(1100, 18, C16_WAVE_TRIANGLE, 5);
}

static void play_error(void) {
    play_sfx(190, 90, C16_WAVE_SAWTOOTH, 8);
}

/* =========================================================================
 * Window Manager State
 * ========================================================================= */
#define WIN_TERM   0u
#define WIN_PAINT  1u
#define WIN_IOMON  2u
#define NUM_WINS   3u

typedef struct {
    int16_t x, y, w, h;
    int16_t saved_x, saved_y, saved_w, saved_h;
    int16_t min_w, min_h, max_w, max_h;
    bool open;
    bool minimized;
    bool maximized;
    bool resizable;
    char title[20];
} Window;

static Window wins[NUM_WINS];
static uint8_t z_order[NUM_WINS] = { WIN_PAINT, WIN_IOMON, WIN_TERM }; /* back -> front */
static int8_t focused_win = (int8_t)WIN_TERM;

/* Drag / resize interaction mode */
#define DRAG_NONE      0u
#define DRAG_MOVE      1u
#define DRAG_RESIZE_BR 2u
#define DRAG_RESIZE_R  3u
#define DRAG_RESIZE_B  4u
#define DRAG_SCROLLBAR 5u
#define DRAG_PAINT_L   6u
#define DRAG_PAINT_R   7u

static uint8_t drag_mode = DRAG_NONE;
static uint8_t drag_win = 0u;
static int16_t drag_off_x = 0, drag_off_y = 0;
static int16_t drag_orig_w = 0, drag_orig_h = 0;

/* Context menu & Start menu state */
#define MENU_NONE    0u
#define MENU_START   1u
#define MENU_CONTEXT 2u

static uint8_t active_menu = MENU_NONE;
static int16_t menu_x = 0, menu_y = 0;

#define MENU_ITEMS 6u
static const char *const menu_labels[MENU_ITEMS] = {
    "Terminal",
    "Paint Pad",
    "I/O Monitor",
    "Next Theme",
    "Cascade Wins",
    "Reset Desk"
};

/* Desktop Icons */
#define NUM_ICONS 4u
static const char *const icon_labels[NUM_ICONS] = {
    "TERM", "PAINT", "IOMON", "THEME"
};

/* Global theme & uptime */
static uint8_t cur_theme = 0u;
static uint16_t frame_count = 0u;
static uint8_t uptime_sub = 0u;
static uint8_t uptime_sec = 0u;
static uint16_t uptime_min = 0u;
static bool screen_dirty = true;

/* =========================================================================
 * Terminal State
 * ========================================================================= */
#define TERM_HIST     64u
#define TERM_MAX_COLS 50u
#define TERM_IN_MAX   56u
#define CMD_HIST_MAX  10u

static char term_lines[TERM_HIST][TERM_MAX_COLS + 1u];
static uint8_t term_lens[TERM_HIST];
static uint8_t term_colors[TERM_HIST];
static uint16_t term_total = 0u;      /* total lines ever written */
static uint16_t term_scroll = 0u;     /* lines scrolled up from bottom */
static uint8_t term_def_color = TC_GREEN;

static char input_buf[TERM_IN_MAX + 1u];
static uint16_t input_len = 0u;
static uint16_t input_pos = 0u;

static char cmd_hist[CMD_HIST_MAX][TERM_IN_MAX + 1u];
static uint8_t cmd_hist_count = 0u;
static int8_t cmd_hist_browse = -1;

/* =========================================================================
 * Paint Pad State (120 x 72 pixels = 60 x 72 = 4,320 bytes 4bpp canvas)
 * ========================================================================= */
#define PAINT_W      120
#define PAINT_H      72
#define PAINT_W_B    60
#define PAINT_PAL_N  12u

static uint8_t paint_buf[PAINT_W_B * PAINT_H];
static uint8_t paint_color = COL_CYAN;
static uint8_t paint_brush = 2u; /* 1, 2, or 3 */
static int16_t paint_last_x = -1, paint_last_y = -1;

static const uint8_t paint_palette[PAINT_PAL_N] = {
    COL_WHITE, COL_BLACK, COL_RED, COL_ORANGE,
    COL_YELLOW, COL_GREEN, COL_CYAN, COL_TITLE_ACT,
    COL_PURPLE, COL_FACE, COL_DARK, COL_MUTED
};

static void paint_clear(uint8_t bg) {
    uint8_t packed = (uint8_t)((bg << 4) | (bg & 0x0Fu));
    memset(paint_buf, packed, sizeof(paint_buf));
}

static inline void paint_plot_px(int16_t px, int16_t py, uint8_t col) {
    uint16_t off;
    if ((uint16_t)px >= (uint16_t)PAINT_W || (uint16_t)py >= (uint16_t)PAINT_H) return;
    off = (uint16_t)py * PAINT_W_B + ((uint16_t)px >> 1);
    if (((uint16_t)px & 1u) == 0u) {
        paint_buf[off] = (uint8_t)((paint_buf[off] & 0x0Fu) | (uint8_t)(col << 4));
    } else {
        paint_buf[off] = (uint8_t)((paint_buf[off] & 0xF0u) | (col & 0x0Fu));
    }
}

static void paint_dab(int16_t cx, int16_t cy, uint8_t col) {
    if (paint_brush <= 1u) {
        paint_plot_px(cx, cy, col);
    } else if (paint_brush == 2u) {
        if ((uint16_t)cx < (uint16_t)(PAINT_W - 1) && (uint16_t)cy < (uint16_t)(PAINT_H - 1)) {
            uint16_t off = (uint16_t)cy * PAINT_W_B + ((uint16_t)cx >> 1);
            if (((uint16_t)cx & 1u) == 0u) {
                uint8_t packed = (uint8_t)((col << 4) | (col & 0x0Fu));
                paint_buf[off] = packed;
                paint_buf[off + PAINT_W_B] = packed;
                return;
            }
        }
        paint_plot_px(cx, cy, col);
        paint_plot_px(cx + 1, cy, col);
        paint_plot_px(cx, cy + 1, col);
        paint_plot_px(cx + 1, cy + 1, col);
    } else {
        int16_t dy, dx;
        for (dy = -1; dy <= 1; dy++) {
            for (dx = -1; dx <= 1; dx++) {
                paint_plot_px(cx + dx, cy + dy, col);
            }
        }
    }
}

static void paint_line(int16_t x0, int16_t y0, int16_t x1, int16_t y1, uint8_t col) {
    int16_t dx = x1 - x0;
    int16_t dy = y1 - y0;
    int16_t sx = (dx >= 0) ? 1 : -1;
    int16_t sy = (dy >= 0) ? 1 : -1;
    int16_t err, e2;
    uint8_t hi = (uint8_t)(col << 4);
    uint8_t lo = (uint8_t)(col & 0x0Fu);
    uint8_t packed = (uint8_t)(hi | lo);
    if (dx < 0) dx = -dx;
    if (dy < 0) dy = -dy;
    err = dx - dy;
    for (;;) {
        if (paint_brush == 2u &&
            (uint16_t)x0 < (uint16_t)(PAINT_W - 1) &&
            (uint16_t)y0 < (uint16_t)(PAINT_H - 1)) {
            uint16_t off = (uint16_t)y0 * PAINT_W_B + ((uint16_t)x0 >> 1);
            if (((uint16_t)x0 & 1u) == 0u) {
                paint_buf[off] = packed;
                paint_buf[off + PAINT_W_B] = packed;
            } else {
                paint_buf[off] = (uint8_t)((paint_buf[off] & 0xF0u) | lo);
                paint_buf[off + 1u] = (uint8_t)((paint_buf[off + 1u] & 0x0Fu) | hi);
                paint_buf[off + PAINT_W_B] = (uint8_t)((paint_buf[off + PAINT_W_B] & 0xF0u) | lo);
                paint_buf[off + PAINT_W_B + 1u] = (uint8_t)((paint_buf[off + PAINT_W_B + 1u] & 0x0Fu) | hi);
            }
        } else {
            paint_dab(x0, y0, col);
        }
        if (x0 == x1 && y0 == y1) break;
        e2 = err << 1;
        if (e2 > -dy) { err -= dy; x0 += sx; }
        if (e2 < dx)  { err += dx; y0 += sy; }
    }
}

static void paint_seed_art(void) {
    paint_clear(COL_TERM_BG);
    /* Cute starter doodle: retro mountain & sun */
    paint_brush = 2u;
    paint_line(8, 56, 36, 26, COL_PURPLE);
    paint_line(36, 26, 62, 56, COL_PURPLE);
    paint_line(46, 56, 78, 18, COL_CYAN);
    paint_line(78, 18, 110, 56, COL_CYAN);
    paint_line(6, 58, 114, 58, COL_GREEN);
    paint_brush = 3u;
    paint_dab(22, 16, COL_YELLOW);
    paint_dab(24, 16, COL_ORANGE);
    paint_brush = 2u;
}

/* =========================================================================
 * Input State (Mouse + 3-Key Rollover Keyboard)
 * ========================================================================= */
static int16_t mouse_x = 160, mouse_y = 120;
static int16_t prev_mx = -1, prev_my = -1;
static uint8_t mouse_btn = 0u, prev_mbtn = 0u;
static int8_t mouse_wheel = 0;
static int8_t last_wheel_vis = 0;
static uint8_t wheel_vis_timer = 0u;

static uint8_t keys_cur[3] = { 0, 0, 0 };
static uint8_t keys_prev[3] = { 0, 0, 0 };
static uint8_t mods_cur = 0u, mods_prev = 0u;
static uint8_t pad1_cur = 0u, pad1_prev = 0u;
static uint8_t pad2_cur = 0u, pad2_prev = 0u;
static bool caps_lock = false;

static uint8_t repeat_key = 0u;
static uint8_t repeat_timer = 0u;

/* USB HID Usage Page 0x07 scancodes */
#define HID_A          0x04u
#define HID_Z          0x1Du
#define HID_1          0x1Eu
#define HID_0          0x27u
#define HID_ENTER      0x28u
#define HID_ESC        0x29u
#define HID_BACKSPACE  0x2Au
#define HID_TAB        0x2Bu
#define HID_SPACE      0x2Cu
#define HID_CAPS       0x39u
#define HID_HOME       0x4Au
#define HID_PGUP       0x4Bu
#define HID_DELETE     0x4Cu
#define HID_END        0x4Du
#define HID_PGDN       0x4Eu
#define HID_RIGHT      0x4Fu
#define HID_LEFT       0x50u
#define HID_DOWN       0x51u
#define HID_UP         0x52u
#define HID_KP_DIV     0x54u
#define HID_KP_MUL     0x55u
#define HID_KP_SUB     0x56u
#define HID_KP_ADD     0x57u
#define HID_KP_ENTER   0x58u
#define HID_KP_1       0x59u
#define HID_KP_9       0x61u
#define HID_KP_0       0x62u
#define HID_KP_DOT     0x63u

static const char hid_num_lo[10] = "1234567890";
static const char hid_num_hi[10] = "!@#$%^&*()";
/* HID 0x2D..0x38 */
static const char hid_sym_lo[12] = "-=[]\\#;'`,./";
static const char hid_sym_hi[12] = "_+{}|~:\"~<>?";

static char hid_to_ascii(uint8_t hid, uint8_t mods) {
    bool shift = (mods & C16_MOD_SHIFT) != 0u;
    if (hid >= HID_A && hid <= HID_Z) {
        bool upper = shift ^ caps_lock;
        return (char)((upper ? 'A' : 'a') + (hid - HID_A));
    }
    if (hid >= HID_1 && hid <= HID_0) {
        uint8_t idx = (uint8_t)(hid - HID_1);
        return shift ? hid_num_hi[idx] : hid_num_lo[idx];
    }
    if (hid == HID_SPACE) return ' ';
    if (hid >= 0x2Du && hid <= 0x38u) {
        uint8_t idx = (uint8_t)(hid - 0x2Du);
        if (hid == 0x32u) return shift ? '~' : '#'; /* Non-US #/~ */
        return shift ? hid_sym_hi[idx] : hid_sym_lo[idx];
    }
    if (hid == HID_KP_DIV) return '/';
    if (hid == HID_KP_MUL) return '*';
    if (hid == HID_KP_SUB) return '-';
    if (hid == HID_KP_ADD) return '+';
    if (hid >= HID_KP_1 && hid <= HID_KP_9) return (char)('1' + (hid - HID_KP_1));
    if (hid == HID_KP_0) return '0';
    if (hid == HID_KP_DOT) return '.';
    return 0;
}

static void hid_key_name(uint8_t hid, char *out) {
    if (hid == 0u) { strcpy(out, "---"); return; }
    if (hid >= HID_A && hid <= HID_Z) {
        out[0] = (char)('A' + (hid - HID_A));
        out[1] = 0;
        return;
    }
    if (hid >= HID_1 && hid <= HID_0) {
        out[0] = hid_num_lo[hid - HID_1];
        out[1] = 0;
        return;
    }
    switch (hid) {
        case HID_ENTER:     strcpy(out, "ENT"); return;
        case HID_KP_ENTER:  strcpy(out, "KPN"); return;
        case HID_ESC:       strcpy(out, "ESC"); return;
        case HID_BACKSPACE: strcpy(out, "BSP"); return;
        case HID_TAB:       strcpy(out, "TAB"); return;
        case HID_SPACE:     strcpy(out, "SPC"); return;
        case HID_CAPS:      strcpy(out, "CAP"); return;
        case HID_HOME:      strcpy(out, "HOM"); return;
        case HID_END:       strcpy(out, "END"); return;
        case HID_PGUP:      strcpy(out, "PGU"); return;
        case HID_PGDN:      strcpy(out, "PGD"); return;
        case HID_DELETE:    strcpy(out, "DEL"); return;
        case HID_RIGHT:     strcpy(out, "RGT"); return;
        case HID_LEFT:      strcpy(out, "LFT"); return;
        case HID_DOWN:      strcpy(out, "DWN"); return;
        case HID_UP:        strcpy(out, "UP");  return;
        default: {
            char c = hid_to_ascii(hid, 0u);
            if (c) { out[0] = c; out[1] = 0; return; }
            out[0] = 'x';
            out[1] = hex_digits[hid >> 4];
            out[2] = hex_digits[hid & 0x0Fu];
            out[3] = 0;
            return;
        }
    }
}

/* =========================================================================
 * Terminal Helpers & Command Execution
 * ========================================================================= */
static uint16_t term_vis_cols(void) {
    int16_t inner = wins[WIN_TERM].w - 16; /* 2px border + 4px pad + 10px scrollbar */
    if (inner < 24) inner = 24;
    {
        uint16_t cols = (uint16_t)inner / 6u;
        if (cols > TERM_MAX_COLS) cols = TERM_MAX_COLS;
        return cols;
    }
}

static uint16_t term_vis_rows(void) {
    int16_t inner = wins[WIN_TERM].h - (TITLE_H + 6); /* titlebar + borders + pad */
    if (inner < 16) inner = 16;
    return (uint16_t)inner / 8u; /* includes 1 bottom input prompt row */
}

static uint16_t term_max_scroll(void) {
    uint16_t out_rows = term_vis_rows();
    uint16_t stored = (term_total < TERM_HIST) ? term_total : TERM_HIST;
    if (out_rows <= 1u) return 0u;
    out_rows--; /* reserve last row for prompt */
    if (stored <= out_rows) return 0u;
    return (uint16_t)(stored - out_rows);
}

static void term_clamp_scroll(void) {
    uint16_t ms = term_max_scroll();
    if (term_scroll > ms) term_scroll = ms;
}

static void term_push_line(const char *text, uint8_t tc) {
    uint16_t slot = term_total & (TERM_HIST - 1u);
    uint16_t i = 0u;
    while (i < TERM_MAX_COLS && text[i] != '\0') {
        uint8_t c = (uint8_t)text[i];
        if (c < 32u || c > 126u) c = '?';
        term_lines[slot][i] = (char)c;
        i++;
    }
    term_lines[slot][i] = '\0';
    term_lens[slot] = (uint8_t)i;
    term_colors[slot] = tc;
    term_total++;
    term_scroll = 0u;
    screen_dirty = true;
}

static void term_clear(void) {
    term_total = 0u;
    term_scroll = 0u;
    screen_dirty = true;
}

static void apply_theme(uint8_t idx) {
    cur_theme = idx & 3u;
    c16_pal(themes[cur_theme]);
    c16_bgc(COL_BG);
    screen_dirty = true;
}

/* Forward declarations for window manager actions */
static void wm_raise(uint8_t id);
static void wm_open_focus(uint8_t id);
static void wm_cascade(void);
static void wm_reset_layout(void);

/* Simple integer expression evaluator for `calc` (+, -, *, /, %, unary -) */
static const char *calc_p;
static bool calc_err;

static void calc_skip_ws(void) {
    while (*calc_p == ' ' || *calc_p == '\t') calc_p++;
}

static int16_t calc_parse_expr(void);

static int16_t calc_parse_factor(void) {
    int16_t sign = 1;
    int16_t val = 0;
    calc_skip_ws();
    if (*calc_p == '-') { sign = -1; calc_p++; calc_skip_ws(); }
    else if (*calc_p == '+') { calc_p++; calc_skip_ws(); }

    if (*calc_p == '(') {
        calc_p++;
        val = calc_parse_expr();
        calc_skip_ws();
        if (*calc_p == ')') calc_p++;
        else calc_err = true;
        return (int16_t)(sign * val);
    }
    if (!isdigit((unsigned char)*calc_p)) {
        calc_err = true;
        return 0;
    }
    while (isdigit((unsigned char)*calc_p)) {
        val = (int16_t)(val * 10 + (*calc_p - '0'));
        calc_p++;
    }
    return (int16_t)(sign * val);
}

static int16_t calc_parse_term(void) {
    int16_t lhs = calc_parse_factor();
    for (;;) {
        char op;
        int16_t rhs;
        calc_skip_ws();
        op = *calc_p;
        if (op != '*' && op != '/' && op != '%') break;
        calc_p++;
        rhs = calc_parse_factor();
        if (op == '*') lhs = (int16_t)(lhs * rhs);
        else if (rhs == 0) { calc_err = true; return 0; }
        else if (op == '/') lhs = (int16_t)(lhs / rhs);
        else lhs = (int16_t)(lhs % rhs);
    }
    return lhs;
}

static int16_t calc_parse_expr(void) {
    int16_t lhs = calc_parse_term();
    for (;;) {
        char op;
        int16_t rhs;
        calc_skip_ws();
        op = *calc_p;
        if (op != '+' && op != '-') break;
        calc_p++;
        rhs = calc_parse_term();
        if (op == '+') lhs = (int16_t)(lhs + rhs);
        else lhs = (int16_t)(lhs - rhs);
    }
    return lhs;
}

/* Command table for Tab auto-completion */
static const char *const cmd_list[] = {
    "help", "clear", "about", "echo", "calc", "theme", "color",
    "beep", "melody", "mute", "sys", "ls", "cat", "open", "close",
    "paint", "iomon", "size", "move", "title", "rand", "uptime",
    "matrix", "reset"
};
#define CMD_LIST_LEN 24u

static void term_tab_complete(void) {
    uint16_t i, match_idx = 0u, matches = 0u;
    if (input_len == 0u) return;
    /* Only complete first word */
    for (i = 0u; i < input_len; i++) {
        if (input_buf[i] == ' ') return;
    }
    for (i = 0u; i < CMD_LIST_LEN; i++) {
        if (strncmp(cmd_list[i], input_buf, input_len) == 0) {
            match_idx = i;
            matches++;
        }
    }
    if (matches == 1u) {
        strcpy(input_buf, cmd_list[match_idx]);
        input_len = (uint16_t)strlen(input_buf);
        input_pos = input_len;
        play_click();
        screen_dirty = true;
    } else if (matches > 1u) {
        char line[TERM_MAX_COLS + 1u];
        line[0] = '\0';
        for (i = 0u; i < CMD_LIST_LEN; i++) {
            if (strncmp(cmd_list[i], input_buf, input_len) == 0) {
                if (strlen(line) + strlen(cmd_list[i]) + 2u < TERM_MAX_COLS) {
                    if (line[0] != '\0') strcat(line, " ");
                    strcat(line, cmd_list[i]);
                }
            }
        }
        term_push_line(line, TC_YELLOW);
    }
}

static bool streq_ci(const char *a, const char *b) {
    while (*a && *b) {
        if (tolower((unsigned char)*a) != tolower((unsigned char)*b)) return false;
        a++; b++;
    }
    return *a == '\0' && *b == '\0';
}

static void term_exec_cmd(const char *raw) {
    char cmd[20];
    const char *p = raw;
    const char *arg;
    uint16_t clen = 0u;
    char buf[TERM_MAX_COLS + 1u];

    /* Echo prompt + command into scrollback (zero snprintf!) */
    buf[0] = 'c'; buf[1] = '1'; buf[2] = '6'; buf[3] = '>'; buf[4] = ' ';
    strncpy(buf + 5, raw, TERM_MAX_COLS - 5u);
    buf[TERM_MAX_COLS] = '\0';
    term_push_line(buf, TC_CYAN);

    while (*p == ' ') p++;
    if (*p == '\0') return;

    /* Record in command history */
    if (cmd_hist_count == 0u || strcmp(cmd_hist[cmd_hist_count - 1u], p) != 0) {
        if (cmd_hist_count < CMD_HIST_MAX) {
            strncpy(cmd_hist[cmd_hist_count], p, TERM_IN_MAX);
            cmd_hist[cmd_hist_count][TERM_IN_MAX] = '\0';
            cmd_hist_count++;
        } else {
            uint8_t k;
            for (k = 1u; k < CMD_HIST_MAX; k++) {
                strcpy(cmd_hist[k - 1u], cmd_hist[k]);
            }
            strncpy(cmd_hist[CMD_HIST_MAX - 1u], p, TERM_IN_MAX);
            cmd_hist[CMD_HIST_MAX - 1u][TERM_IN_MAX] = '\0';
        }
    }
    cmd_hist_browse = -1;

    /* Extract command word (split on space or ':') and lowercase in-place */
    while (*p && *p != ' ' && *p != ':' && clen < 19u) {
        char ch = *p++;
        if (ch >= 'A' && ch <= 'Z') ch = (char)(ch + 32);
        cmd[clen++] = ch;
    }
    cmd[clen] = '\0';
    if (*p == ':') p++;
    while (*p == ' ') p++;
    arg = p;

    switch (cmd[0]) {
    case 'h':
    case '?':
        if (strcmp(cmd, "help") == 0 || cmd[0] == '?') {
            term_push_line("=== DESK-16 Commands ===", TC_YELLOW);
            term_push_line("help clear about sys uptime", TC_WHITE);
            term_push_line("echo <t>  calc <e>  rand [n]", TC_WHITE);
            term_push_line("ls  cat <f>  theme [0-3]", TC_WHITE);
            term_push_line("color  beep [hz]  melody mute", TC_WHITE);
            term_push_line("open/close <paint|iomon>", TC_WHITE);
            term_push_line("size/move/title/matrix/reset", TC_WHITE);
            term_push_line("Tip: Tab completes, wheel scrolls!", TC_CYAN);
            return;
        }
        break;
    case 'c':
        if (strcmp(cmd, "clear") == 0 || strcmp(cmd, "cls") == 0) {
            term_clear();
            return;
        }
        if (strcmp(cmd, "calc") == 0) {
            if (*arg == '\0') {
                term_push_line("Usage: calc <expr> e.g. calc 6*7", TC_YELLOW);
            } else {
                int16_t res;
                calc_p = arg;
                calc_err = false;
                res = calc_parse_expr();
                calc_skip_ws();
                if (calc_err || *calc_p != '\0') {
                    term_push_line("Error: invalid expression", TC_RED);
                    play_error();
                } else {
                    snprintf(buf, sizeof(buf), "= %d (0x%04X)", (int)res, (unsigned)(uint16_t)res);
                    term_push_line(buf, TC_YELLOW);
                }
            }
            return;
        }
        if (strcmp(cmd, "color") == 0) {
            if (*arg == '\0') {
                term_def_color = (uint8_t)((term_def_color + 1u) % 5u);
            } else if (streq_ci(arg, "white"))  term_def_color = TC_WHITE;
            else if (streq_ci(arg, "green"))    term_def_color = TC_GREEN;
            else if (streq_ci(arg, "cyan"))     term_def_color = TC_CYAN;
            else if (streq_ci(arg, "yellow"))   term_def_color = TC_YELLOW;
            else if (streq_ci(arg, "red"))      term_def_color = TC_RED;
            else {
                term_push_line("Colors: white green cyan yellow red", TC_YELLOW);
                return;
            }
            term_push_line("Terminal text color updated.", term_def_color);
            return;
        }
        if (strcmp(cmd, "cat") == 0) {
            if (streq_ci(arg, "readme.txt") || streq_ci(arg, "readme")) {
                term_push_line("--- readme.txt ---", TC_YELLOW);
                term_push_line("Welcome to DESK-16 on Chip16 v2.0!", term_def_color);
                term_push_line("Features movable/resizable windows,", term_def_color);
                term_push_line("USB HID keyboard + 3-key rollover,", term_def_color);
                term_push_line("mouse drag, scroll wheel & paint!", term_def_color);
            } else if (streq_ci(arg, "tips.txt") || streq_ci(arg, "tips")) {
                term_push_line("--- tips.txt ---", TC_YELLOW);
                term_push_line("- Drag titlebar to move a window", term_def_color);
                term_push_line("- Drag corner/edge to resize TERM", term_def_color);
                term_push_line("- Right-click desktop for menu", term_def_color);
                term_push_line("- Use Up/Down for cmd history", term_def_color);
                term_push_line("- Scroll wheel scrolls history!", term_def_color);
            } else {
                term_push_line("Files: readme.txt, tips.txt", TC_YELLOW);
            }
            return;
        }
        if (strcmp(cmd, "close") == 0) {
            if (streq_ci(arg, "paint")) {
                wins[WIN_PAINT].open = false;
                term_push_line("Closed Paint Pad.", term_def_color);
            } else if (streq_ci(arg, "iomon")) {
                wins[WIN_IOMON].open = false;
                term_push_line("Closed I/O Monitor.", term_def_color);
            } else {
                term_push_line("Usage: close <paint|iomon>", TC_YELLOW);
            }
            return;
        }
        break;
    case 'a':
        if (strcmp(cmd, "about") == 0) {
            term_push_line("CHIP-OS 16 (DESK-16) v2.0", TC_YELLOW);
            term_push_line("Written in C99 for cc16 + Chip16", term_def_color);
            term_push_line("320x240 4bpp @ 60Hz, 64KB RAM", term_def_color);
            term_push_line("Drag title/corner to move/resize!", TC_CYAN);
            return;
        }
        break;
    case 'e':
        if (strcmp(cmd, "echo") == 0) {
            term_push_line(arg, term_def_color);
            return;
        }
        break;
    case 't':
        if (strcmp(cmd, "theme") == 0) {
            uint8_t next = (uint8_t)((cur_theme + 1u) & 3u);
            if (*arg != '\0') {
                if (isdigit((unsigned char)*arg)) {
                    next = (uint8_t)((*arg - '0') & 3u);
                } else {
                    uint8_t i;
                    for (i = 0u; i < NUM_THEMES; i++) {
                        if (streq_ci(arg, theme_names[i])) { next = i; break; }
                    }
                }
            }
            apply_theme(next);
            snprintf(buf, sizeof(buf), "Theme: %u (%s)", (unsigned)cur_theme, theme_names[cur_theme]);
            term_push_line(buf, TC_YELLOW);
            play_click();
            return;
        }
        if (strcmp(cmd, "title") == 0) {
            if (*arg == '\0') {
                strcpy(wins[WIN_TERM].title, "TERM-16");
            } else {
                strncpy(wins[WIN_TERM].title, arg, 12u);
                wins[WIN_TERM].title[12] = '\0';
            }
            term_push_line("Title updated.", term_def_color);
            return;
        }
        break;
    case 'b':
        if (strcmp(cmd, "beep") == 0) {
            uint16_t hz = (*arg != '\0') ? (uint16_t)atoi(arg) : 660u;
            if (hz < 60u) hz = 60u;
            if (hz > 4000u) hz = 4000u;
            play_sfx(hz, 120, C16_WAVE_PULSE, 9);
            snprintf(buf, sizeof(buf), "Beep %u Hz (120 ms)", (unsigned)hz);
            term_push_line(buf, term_def_color);
            return;
        }
        break;
    case 'm':
        if (strcmp(cmd, "matrix") == 0) {
            uint16_t rng = c16_rnd(0xFFFFu) | 1u;
            uint8_t row, col;
            for (row = 0u; row < 6u; row++) {
                uint16_t slot = term_total & (TERM_HIST - 1u);
                char *dst = term_lines[slot];
                for (col = 0u; col < 22u; col++) {
                    rng ^= (uint16_t)(rng << 7);
                    rng ^= (uint16_t)(rng >> 9);
                    rng ^= (uint16_t)(rng << 8);
                    dst[col] = hex_digits[rng & 0x0Fu];
                }
                dst[22] = '\0';
                term_lens[slot] = 22u;
                term_colors[slot] = (row & 1u) ? TC_GREEN : TC_CYAN;
                term_total++;
            }
            term_scroll = 0u;
            term_push_line("-- scroll up w/ wheel --", TC_YELLOW);
            return;
        }
        if (strcmp(cmd, "melody") == 0) {
            if (!g_muted) {
                c16_snc(0);
                c16_sng(C16_SNG_AD(0, 3), C16_SNG_VTSR(8, C16_WAVE_PULSE, 6, 3));
                c16_snp(523, 80);
                c16_snc(1);
                c16_sng(C16_SNG_AD(1, 3), C16_SNG_VTSR(7, C16_WAVE_TRIANGLE, 7, 4));
                c16_snp(659, 140);
                c16_snc(2);
                c16_sng(C16_SNG_AD(2, 4), C16_SNG_VTSR(6, C16_WAVE_TRIANGLE, 6, 4));
                c16_snp(784, 200);
            }
            term_push_line("Playing C-major synth chord!", TC_YELLOW);
            return;
        }
        if (strcmp(cmd, "mute") == 0) {
            g_muted = !g_muted;
            if (g_muted) c16_snd0();
            term_push_line(g_muted ? "Audio muted." : "Audio enabled.", TC_YELLOW);
            return;
        }
        if (strcmp(cmd, "move") == 0) {
            int16_t nx, ny;
            const char *q = arg;
            if (*q == '\0') {
                term_push_line("Usage: move <x> <y>", TC_YELLOW);
            } else {
                nx = (int16_t)atoi(q);
                while (*q && *q != ' ' && *q != ',') q++;
                if (*q) q++;
                while (*q == ' ') q++;
                ny = (int16_t)atoi(q);
                if (nx < 0) nx = 0;
                if (ny < 0) ny = 0;
                if (nx + wins[WIN_TERM].w > SCREEN_W) nx = SCREEN_W - wins[WIN_TERM].w;
                if (ny + wins[WIN_TERM].h > DESK_H)   ny = DESK_H - wins[WIN_TERM].h;
                wins[WIN_TERM].x = nx & ~1;
                wins[WIN_TERM].y = ny;
                wins[WIN_TERM].maximized = false;
                snprintf(buf, sizeof(buf), "Moved to (%d, %d)", (int)wins[WIN_TERM].x, (int)wins[WIN_TERM].y);
                term_push_line(buf, term_def_color);
            }
            return;
        }
        break;
    case 's':
        if (strcmp(cmd, "sys") == 0) {
            term_push_line("CPU: Chip16 v2.0 @ 1MHz (IP16)", TC_WHITE);
            snprintf(buf, sizeof(buf), "TERM: %dx%d px (%ux%u)",
                     (int)wins[WIN_TERM].w, (int)wins[WIN_TERM].h,
                     (unsigned)term_vis_cols(), (unsigned)term_vis_rows());
            term_push_line(buf, term_def_color);
            snprintf(buf, sizeof(buf), "MOUSE: %d,%d THEME: %s",
                     (int)mouse_x, (int)mouse_y, theme_names[cur_theme]);
            term_push_line(buf, term_def_color);
            return;
        }
        if (strcmp(cmd, "size") == 0) {
            int16_t nw, nh;
            const char *q = arg;
            nw = (int16_t)atoi(q);
            while (*q && *q != ' ' && *q != 'x' && *q != ',') q++;
            if (*q) q++;
            while (*q == ' ') q++;
            nh = (int16_t)atoi(q);
            if (nw < wins[WIN_TERM].min_w || nh < wins[WIN_TERM].min_h) {
                snprintf(buf, sizeof(buf), "Usage: size <w> <h> (min %dx%d)",
                         (int)wins[WIN_TERM].min_w, (int)wins[WIN_TERM].min_h);
                term_push_line(buf, TC_YELLOW);
            } else {
                if (nw > wins[WIN_TERM].max_w) nw = wins[WIN_TERM].max_w;
                if (nh > wins[WIN_TERM].max_h) nh = wins[WIN_TERM].max_h;
                nw &= ~1;
                wins[WIN_TERM].w = nw;
                wins[WIN_TERM].h = nh;
                wins[WIN_TERM].maximized = false;
                if (wins[WIN_TERM].x + nw > SCREEN_W) wins[WIN_TERM].x = (int16_t)((SCREEN_W - nw) & ~1);
                if (wins[WIN_TERM].y + nh > DESK_H)   wins[WIN_TERM].y = (int16_t)(DESK_H - nh);
                term_clamp_scroll();
                snprintf(buf, sizeof(buf), "Resized to %dx%d (%ux%u)",
                         (int)nw, (int)nh, (unsigned)term_vis_cols(), (unsigned)term_vis_rows());
                term_push_line(buf, term_def_color);
            }
            return;
        }
        break;
    case 'l':
        if (strcmp(cmd, "ls") == 0) {
            term_push_line("readme.txt    tips.txt", TC_WHITE);
            term_push_line("term.app  paint.app  iomon.app", TC_CYAN);
            return;
        }
        break;
    case 'p':
        if (strcmp(cmd, "paint") == 0) {
            wm_open_focus(WIN_PAINT);
            term_push_line("Opened Paint Pad.", term_def_color);
            return;
        }
        break;
    case 'i':
        if (strcmp(cmd, "iomon") == 0) {
            wm_open_focus(WIN_IOMON);
            term_push_line("Opened I/O Monitor.", term_def_color);
            return;
        }
        break;
    case 'o':
        if (strcmp(cmd, "open") == 0) {
            if (streq_ci(arg, "paint") || streq_ci(arg, "paint.app")) {
                wm_open_focus(WIN_PAINT);
                term_push_line("Opened Paint Pad.", term_def_color);
            } else if (streq_ci(arg, "iomon") || streq_ci(arg, "iomon.app")) {
                wm_open_focus(WIN_IOMON);
                term_push_line("Opened I/O Monitor.", term_def_color);
            } else {
                term_push_line("Usage: open <paint|iomon>", TC_YELLOW);
            }
            return;
        }
        break;
    case 'r':
        if (strcmp(cmd, "rand") == 0) {
            uint16_t maxv = (*arg != '\0') ? (uint16_t)atoi(arg) : 100u;
            uint16_t r = c16_rnd(maxv);
            snprintf(buf, sizeof(buf), "rnd(%u) = %u", (unsigned)maxv, (unsigned)r);
            term_push_line(buf, TC_YELLOW);
            return;
        }
        if (strcmp(cmd, "reset") == 0) {
            wm_reset_layout();
            apply_theme(0u);
            term_push_line("Desktop layout & theme reset.", TC_YELLOW);
            return;
        }
        break;
    case 'u':
        if (strcmp(cmd, "uptime") == 0) {
            snprintf(buf, sizeof(buf), "Up %02u:%02u (%u frames)",
                     (unsigned)uptime_min, (unsigned)uptime_sec, (unsigned)frame_count);
            term_push_line(buf, term_def_color);
            return;
        }
        if (strcmp(cmd, "uname") == 0) {
            term_push_line("CHIP-OS 16 v2.0 (Chip16 IP16)", TC_WHITE);
            return;
        }
        break;
    default:
        break;
    }

    snprintf(buf, sizeof(buf), "Unknown: '%s' (try 'help')", cmd);
    term_push_line(buf, TC_RED);
    play_error();
}

/* =========================================================================
 * Window Manager Operations
 * ========================================================================= */
static void wm_raise(uint8_t id) {
    uint8_t i, pos = 0u;
    for (i = 0u; i < NUM_WINS; i++) {
        if (z_order[i] == id) { pos = i; break; }
    }
    for (i = pos; i + 1u < NUM_WINS; i++) {
        z_order[i] = z_order[i + 1u];
    }
    z_order[NUM_WINS - 1u] = id;
    focused_win = (int8_t)id;
    screen_dirty = true;
}

static void wm_pick_top_focus(void) {
    int8_t i;
    focused_win = -1;
    for (i = (int8_t)(NUM_WINS - 1u); i >= 0; i--) {
        uint8_t id = z_order[i];
        if (wins[id].open && !wins[id].minimized) {
            focused_win = (int8_t)id;
            return;
        }
    }
}

static void wm_open_focus(uint8_t id) {
    wins[id].open = true;
    wins[id].minimized = false;
    wm_raise(id);
}

static void wm_toggle_maximize(uint8_t id) {
    Window *w = &wins[id];
    if (!w->resizable) return;
    if (!w->maximized) {
        w->saved_x = w->x;
        w->saved_y = w->y;
        w->saved_w = w->w;
        w->saved_h = w->h;
        w->x = 2;
        w->y = 2;
        w->w = 316;
        w->h = 216;
        w->maximized = true;
    } else {
        w->x = w->saved_x;
        w->y = w->saved_y;
        w->w = w->saved_w;
        w->h = w->saved_h;
        w->maximized = false;
    }
    if (id == WIN_TERM) term_clamp_scroll();
    screen_dirty = true;
}

static void wm_cycle_focus(void) {
    uint8_t k;
    for (k = 1u; k <= NUM_WINS; k++) {
        uint8_t id = (uint8_t)(((focused_win < 0 ? 0 : focused_win) + (int16_t)k) % (int16_t)NUM_WINS);
        if (wins[id].open && !wins[id].minimized) {
            wm_raise(id);
            play_click();
            return;
        }
    }
}

static void wm_cascade(void) {
    wins[WIN_TERM].open = true;  wins[WIN_TERM].minimized = false;  wins[WIN_TERM].maximized = false;
    wins[WIN_PAINT].open = true; wins[WIN_PAINT].minimized = false;
    wins[WIN_IOMON].open = true; wins[WIN_IOMON].minimized = false;

    wins[WIN_PAINT].x = 46;  wins[WIN_PAINT].y = 10;
    wins[WIN_IOMON].x = 64;  wins[WIN_IOMON].y = 28;
    wins[WIN_TERM].x  = 82;  wins[WIN_TERM].y  = 46;
    wins[WIN_TERM].w  = 212; wins[WIN_TERM].h  = 148;
    z_order[0] = WIN_PAINT;
    z_order[1] = WIN_IOMON;
    z_order[2] = WIN_TERM;
    focused_win = (int8_t)WIN_TERM;
    term_clamp_scroll();
    screen_dirty = true;
}

static void wm_reset_layout(void) {
    /* Window 0: Resizable Terminal (clean non-overlapping boot layout!) */
    wins[WIN_TERM].x = 46;
    wins[WIN_TERM].y = 10;
    wins[WIN_TERM].w = 204;
    wins[WIN_TERM].h = 112;
    wins[WIN_TERM].min_w = 128;
    wins[WIN_TERM].min_h = 70;
    wins[WIN_TERM].max_w = 316;
    wins[WIN_TERM].max_h = 216;
    wins[WIN_TERM].open = true;
    wins[WIN_TERM].minimized = false;
    wins[WIN_TERM].maximized = false;
    wins[WIN_TERM].resizable = true;
    strcpy(wins[WIN_TERM].title, "TERM-16");

    /* Window 1: Paint Pad (starts closed, open via icon / menu / `paint`) */
    wins[WIN_PAINT].x = 180;
    wins[WIN_PAINT].y = 10;
    wins[WIN_PAINT].w = 132;
    wins[WIN_PAINT].h = 114;
    wins[WIN_PAINT].min_w = 132;
    wins[WIN_PAINT].min_h = 114;
    wins[WIN_PAINT].max_w = 132;
    wins[WIN_PAINT].max_h = 114;
    wins[WIN_PAINT].open = false;
    wins[WIN_PAINT].minimized = false;
    wins[WIN_PAINT].maximized = false;
    wins[WIN_PAINT].resizable = false;
    strcpy(wins[WIN_PAINT].title, "PAINT-16");

    /* Window 2: Live I/O Monitor (mouse + keyboard + gamepad, zero overlap!) */
    wins[WIN_IOMON].x = 188;
    wins[WIN_IOMON].y = 126;
    wins[WIN_IOMON].w = 130;
    wins[WIN_IOMON].h = 94;
    wins[WIN_IOMON].min_w = 130;
    wins[WIN_IOMON].min_h = 94;
    wins[WIN_IOMON].max_w = 130;
    wins[WIN_IOMON].max_h = 94;
    wins[WIN_IOMON].open = true;
    wins[WIN_IOMON].minimized = false;
    wins[WIN_IOMON].maximized = false;
    wins[WIN_IOMON].resizable = false;
    strcpy(wins[WIN_IOMON].title, "IO-MON");

    z_order[0] = WIN_PAINT;
    z_order[1] = WIN_IOMON;
    z_order[2] = WIN_TERM;
    focused_win = (int8_t)WIN_TERM;
    term_clamp_scroll();
    screen_dirty = true;
}

static bool pt_in_rect(int16_t px, int16_t py, int16_t x, int16_t y, int16_t w, int16_t h) {
    return px >= x && px < (x + w) && py >= y && py < (y + h);
}

/* Return topmost visible window under (px, py), or -1 */
static int8_t hit_test_window(int16_t px, int16_t py) {
    int8_t i;
    for (i = (int8_t)(NUM_WINS - 1u); i >= 0; i--) {
        uint8_t id = z_order[i];
        Window *w = &wins[id];
        if (w->open && !w->minimized && pt_in_rect(px, py, w->x, w->y, w->w, w->h)) {
            return (int8_t)id;
        }
    }
    return -1;
}

/* =========================================================================
 * Menu Action Handler
 * ========================================================================= */
static void exec_menu_item(uint8_t item) {
    active_menu = MENU_NONE;
    play_click();
    switch (item) {
        case 0u: wm_open_focus(WIN_TERM);  break;
        case 1u: wm_open_focus(WIN_PAINT); break;
        case 2u: wm_open_focus(WIN_IOMON); break;
        case 3u: apply_theme((uint8_t)((cur_theme + 1u) & 3u)); break;
        case 4u: wm_cascade(); break;
        case 5u: wm_reset_layout(); apply_theme(0u); break;
        default: break;
    }
    screen_dirty = true;
}

/* =========================================================================
 * Keyboard Processing (3-Key Rollover + Repeat + Terminal Editing)
 * ========================================================================= */
static bool key_in_slots(uint8_t k, const uint8_t slots[3]) {
    return k != 0u && (slots[0] == k || slots[1] == k || slots[2] == k);
}

static void handle_key_event(uint8_t hid, uint8_t mods) {
    if (hid == HID_CAPS) {
        caps_lock = !caps_lock;
        screen_dirty = true;
        return;
    }

    /* Global shortcut: Alt+Tab cycles focused window */
    if (hid == HID_TAB && (mods & C16_MOD_ALT)) {
        wm_cycle_focus();
        return;
    }

    /* Escape closes open menus */
    if (hid == HID_ESC && active_menu != MENU_NONE) {
        active_menu = MENU_NONE;
        screen_dirty = true;
        return;
    }

    /* Only route typing keys to Terminal when open, not minimized, and focused */
    if (focused_win != (int8_t)WIN_TERM || !wins[WIN_TERM].open || wins[WIN_TERM].minimized) {
        return;
    }

    /* Ctrl shortcuts in Terminal */
    if (mods & C16_MOD_CTRL) {
        if (hid == (uint8_t)(HID_A + ('l' - 'a'))) {
            term_clear();
            return;
        }
        if (hid == (uint8_t)(HID_A + ('c' - 'a'))) {
            char buf[TERM_MAX_COLS + 1u];
            snprintf(buf, sizeof(buf), "c16> %s^C", input_buf);
            term_push_line(buf, TC_RED);
            input_len = 0u;
            input_pos = 0u;
            input_buf[0] = '\0';
            cmd_hist_browse = -1;
            return;
        }
        if (hid == (uint8_t)(HID_A + ('u' - 'a'))) {
            input_len = 0u;
            input_pos = 0u;
            input_buf[0] = '\0';
            screen_dirty = true;
            return;
        }
        return;
    }

    if (hid == HID_ENTER || hid == HID_KP_ENTER) {
        char line_copy[TERM_IN_MAX + 1u];
        strcpy(line_copy, input_buf);
        input_len = 0u;
        input_pos = 0u;
        input_buf[0] = '\0';
        term_exec_cmd(line_copy);
        screen_dirty = true;
        return;
    }

    if (hid == HID_BACKSPACE) {
        if (input_pos > 0u) {
            uint16_t i;
            for (i = input_pos - 1u; i < input_len; i++) {
                input_buf[i] = input_buf[i + 1u];
            }
            input_pos--;
            input_len--;
            term_scroll = 0u;
            screen_dirty = true;
        }
        return;
    }

    if (hid == HID_DELETE) {
        if (input_pos < input_len) {
            uint16_t i;
            for (i = input_pos; i < input_len; i++) {
                input_buf[i] = input_buf[i + 1u];
            }
            input_len--;
            screen_dirty = true;
        }
        return;
    }

    if (hid == HID_LEFT) {
        if (input_pos > 0u) { input_pos--; screen_dirty = true; }
        return;
    }
    if (hid == HID_RIGHT) {
        if (input_pos < input_len) { input_pos++; screen_dirty = true; }
        return;
    }
    if (hid == HID_HOME) {
        input_pos = 0u;
        screen_dirty = true;
        return;
    }
    if (hid == HID_END) {
        input_pos = input_len;
        screen_dirty = true;
        return;
    }

    if (hid == HID_PGUP) {
        uint16_t ms = term_max_scroll();
        term_scroll = (uint16_t)(term_scroll + 3u);
        if (term_scroll > ms) term_scroll = ms;
        screen_dirty = true;
        return;
    }
    if (hid == HID_PGDN) {
        term_scroll = (term_scroll > 3u) ? (uint16_t)(term_scroll - 3u) : 0u;
        screen_dirty = true;
        return;
    }

    /* Command history Up/Down */
    if (hid == HID_UP) {
        if (cmd_hist_count > 0u) {
            if (cmd_hist_browse < 0) cmd_hist_browse = (int8_t)(cmd_hist_count - 1u);
            else if (cmd_hist_browse > 0) cmd_hist_browse--;
            strcpy(input_buf, cmd_hist[cmd_hist_browse]);
            input_len = (uint16_t)strlen(input_buf);
            input_pos = input_len;
            term_scroll = 0u;
            screen_dirty = true;
        }
        return;
    }
    if (hid == HID_DOWN) {
        if (cmd_hist_browse >= 0) {
            cmd_hist_browse++;
            if (cmd_hist_browse >= (int8_t)cmd_hist_count) {
                cmd_hist_browse = -1;
                input_buf[0] = '\0';
                input_len = 0u;
                input_pos = 0u;
            } else {
                strcpy(input_buf, cmd_hist[cmd_hist_browse]);
                input_len = (uint16_t)strlen(input_buf);
                input_pos = input_len;
            }
            screen_dirty = true;
        }
        return;
    }

    if (hid == HID_TAB) {
        term_tab_complete();
        return;
    }

    /* Printable ASCII character */
    {
        char ch = hid_to_ascii(hid, mods);
        if (ch != 0 && input_len < TERM_IN_MAX) {
            uint16_t i;
            for (i = input_len + 1u; i > input_pos; i--) {
                input_buf[i] = input_buf[i - 1u];
            }
            input_buf[input_pos] = ch;
            input_pos++;
            input_len++;
            term_scroll = 0u;
            screen_dirty = true;
        }
    }
}

static void poll_keyboard(void) {
    uint8_t i;
    keys_cur[0] = c16_key0();
    keys_cur[1] = c16_key1();
    keys_cur[2] = c16_key2();
    mods_cur    = c16_key_mods();
    pad1_cur    = (uint8_t)(c16_pad1() & 0xFFu);
    pad2_cur    = (uint8_t)(c16_pad2() & 0xFFu);

    /* Detect any change for live IO-MON refresh */
    if (mods_cur != mods_prev ||
        pad1_cur != pad1_prev ||
        pad2_cur != pad2_prev ||
        keys_cur[0] != keys_prev[0] ||
        keys_cur[1] != keys_prev[1] ||
        keys_cur[2] != keys_prev[2]) {
        if (wins[WIN_IOMON].open && !wins[WIN_IOMON].minimized) {
            screen_dirty = true;
        }
    }

    /* Fire newly pressed keys across all 3 rollover slots */
    for (i = 0u; i < 3u; i++) {
        uint8_t k = keys_cur[i];
        if (k != 0u && !key_in_slots(k, keys_prev)) {
            handle_key_event(k, mods_cur);
            repeat_key = k;
            repeat_timer = 22u;
        }
    }

    /* Key auto-repeat for the most recently pressed still-held key */
    if (repeat_key != 0u) {
        if (key_in_slots(repeat_key, keys_cur)) {
            if (repeat_timer > 0u) {
                repeat_timer--;
            } else {
                handle_key_event(repeat_key, mods_cur);
                repeat_timer = 3u;
            }
        } else {
            repeat_key = 0u;
        }
    }

    keys_prev[0] = keys_cur[0];
    keys_prev[1] = keys_cur[1];
    keys_prev[2] = keys_cur[2];
    mods_prev    = mods_cur;
    pad1_prev    = pad1_cur;
    pad2_prev    = pad2_cur;
}

/* =========================================================================
 * Mouse Input & GUI Interaction Handling
 * ========================================================================= */
static void handle_mouse(void) {
    uint8_t btn_down, btn_up;
    int8_t hit;

    mouse_x     = (int16_t)c16_mouse_x();
    mouse_y     = (int16_t)c16_mouse_y();
    mouse_btn   = c16_mouse_buttons();
    mouse_wheel = c16_mouse_wheel();

    if (mouse_x >= SCREEN_W) mouse_x = SCREEN_W - 1;
    if (mouse_y >= SCREEN_H) mouse_y = SCREEN_H - 1;

    btn_down = (uint8_t)(mouse_btn & (uint8_t)(~prev_mbtn));
    btn_up   = (uint8_t)(prev_mbtn & (uint8_t)(~mouse_btn));

    if (mouse_x != prev_mx || mouse_y != prev_my || mouse_btn != prev_mbtn) {
        screen_dirty = true;
    }

    if (mouse_wheel != 0) {
        last_wheel_vis = mouse_wheel;
        wheel_vis_timer = 24u;
        screen_dirty = true;

        hit = hit_test_window(mouse_x, mouse_y);
        if (hit == (int8_t)WIN_TERM) {
            if (mouse_wheel > 0) {
                uint16_t ms = term_max_scroll();
                term_scroll = (uint16_t)(term_scroll + (uint16_t)mouse_wheel * 2u);
                if (term_scroll > ms) term_scroll = ms;
            } else {
                uint16_t dec = (uint16_t)(-mouse_wheel) * 2u;
                term_scroll = (term_scroll > dec) ? (uint16_t)(term_scroll - dec) : 0u;
            }
        } else if (hit == (int8_t)WIN_PAINT) {
            if (mouse_wheel > 0 && paint_brush < 3u) paint_brush++;
            else if (mouse_wheel < 0 && paint_brush > 1u) paint_brush--;
        }
    } else if (wheel_vis_timer > 0u) {
        wheel_vis_timer--;
        if (wheel_vis_timer == 0u) {
            last_wheel_vis = 0;
            if (wins[WIN_IOMON].open && !wins[WIN_IOMON].minimized) {
                screen_dirty = true;
            }
        }
    }

    /* Release active drags on mouse button up */
    if ((btn_up & C16_MOUSE_LEFT) && drag_mode != DRAG_PAINT_R) {
        drag_mode = DRAG_NONE;
        paint_last_x = -1;
    }
    if ((btn_up & C16_MOUSE_RIGHT) && drag_mode == DRAG_PAINT_R) {
        drag_mode = DRAG_NONE;
        paint_last_x = -1;
    }

    /* Active drag / resize / paint continuations */
    if (drag_mode == DRAG_MOVE && (mouse_btn & C16_MOUSE_LEFT)) {
        Window *w = &wins[drag_win];
        int16_t nx = (mouse_x - drag_off_x) & ~1;
        int16_t ny = mouse_y - drag_off_y;
        if (nx < 0) nx = 0;
        if (ny < 0) ny = 0;
        if (nx + w->w > SCREEN_W) nx = (SCREEN_W - w->w) & ~1;
        if (ny + TITLE_H > DESK_H) ny = DESK_H - TITLE_H;
        w->x = nx;
        w->y = ny;
        w->maximized = false;
        screen_dirty = true;
    } else if ((drag_mode == DRAG_RESIZE_BR || drag_mode == DRAG_RESIZE_R || drag_mode == DRAG_RESIZE_B) &&
               (mouse_btn & C16_MOUSE_LEFT)) {
        Window *w = &wins[drag_win];
        int16_t nw = w->w;
        int16_t nh = w->h;
        if (drag_mode == DRAG_RESIZE_BR || drag_mode == DRAG_RESIZE_R) {
            nw = (drag_orig_w + (mouse_x - drag_off_x)) & ~1;
            if (nw < w->min_w) nw = w->min_w;
            if (nw > w->max_w) nw = w->max_w;
            if (w->x + nw > SCREEN_W) nw = (SCREEN_W - w->x) & ~1;
        }
        if (drag_mode == DRAG_RESIZE_BR || drag_mode == DRAG_RESIZE_B) {
            nh = drag_orig_h + (mouse_y - drag_off_y);
            if (nh < w->min_h) nh = w->min_h;
            if (nh > w->max_h) nh = w->max_h;
            if (w->y + nh > DESK_H) nh = DESK_H - w->y;
        }
        w->w = nw;
        w->h = nh;
        w->maximized = false;
        if (drag_win == WIN_TERM) term_clamp_scroll();
        screen_dirty = true;
    } else if (drag_mode == DRAG_SCROLLBAR && (mouse_btn & C16_MOUSE_LEFT)) {
        Window *w = &wins[WIN_TERM];
        int16_t track_y = w->y + TITLE_H + 11;
        int16_t track_h = w->h - TITLE_H - 25;
        uint16_t ms = term_max_scroll();
        if (track_h > 4 && ms > 0u) {
            int16_t rel = mouse_y - track_y;
            if (rel < 0) rel = 0;
            if (rel > track_h) rel = track_h;
            /* top = max scroll, bottom = 0 */
            term_scroll = (uint16_t)(((uint16_t)(track_h - rel) * ms) / (uint16_t)track_h);
            term_clamp_scroll();
            screen_dirty = true;
        }
    } else if ((drag_mode == DRAG_PAINT_L && (mouse_btn & C16_MOUSE_LEFT)) ||
               (drag_mode == DRAG_PAINT_R && (mouse_btn & C16_MOUSE_RIGHT))) {
        Window *w = &wins[WIN_PAINT];
        int16_t cx = mouse_x - (w->x + 6);
        int16_t cy = mouse_y - (w->y + TITLE_H + 18);
        uint8_t col = (drag_mode == DRAG_PAINT_L) ? paint_color : COL_TERM_BG;
        if (cx >= 0 && cx < PAINT_W && cy >= 0 && cy < PAINT_H) {
            if (paint_last_x >= 0) {
                paint_line(paint_last_x, paint_last_y, cx, cy, col);
            } else {
                paint_dab(cx, cy, col);
            }
            paint_last_x = cx;
            paint_last_y = cy;
            screen_dirty = true;
        } else {
            paint_last_x = -1;
        }
    }

    /* Middle click cycles Paint brush or centers focused window */
    if (btn_down & C16_MOUSE_MIDDLE) {
        hit = hit_test_window(mouse_x, mouse_y);
        if (hit == (int8_t)WIN_PAINT) {
            paint_brush = (uint8_t)((paint_brush % 3u) + 1u);
            play_click();
            screen_dirty = true;
        } else if (hit >= 0) {
            Window *w = &wins[hit];
            wm_raise((uint8_t)hit);
            w->maximized = false;
            w->x = ((SCREEN_W - w->w) >> 1) & ~1;
            w->y = (DESK_H - w->h) >> 1;
            play_click();
            screen_dirty = true;
        }
    }

    /* Left click handling */
    if (btn_down & C16_MOUSE_LEFT) {
        /* 1. Active popup menu? */
        if (active_menu != MENU_NONE) {
            int16_t mh = (int16_t)(MENU_ITEMS * 11u + 4u);
            if (pt_in_rect(mouse_x, mouse_y, menu_x, menu_y, 88, mh)) {
                int16_t idx = (mouse_y - menu_y - 2) / 11;
                if (idx >= 0 && idx < (int16_t)MENU_ITEMS) {
                    exec_menu_item((uint8_t)idx);
                }
                prev_mx = mouse_x; prev_my = mouse_y; prev_mbtn = mouse_btn;
                return;
            } else {
                active_menu = MENU_NONE;
                screen_dirty = true;
            }
        }

        /* 2. Taskbar clicks (y >= DESK_H) */
        if (mouse_y >= DESK_H) {
            /* Start button [C16] at x=2..38 */
            if (mouse_x >= 2 && mouse_x < 38) {
                active_menu = (active_menu == MENU_START) ? MENU_NONE : MENU_START;
                menu_x = 2;
                menu_y = DESK_H - (int16_t)(MENU_ITEMS * 11u + 4u);
                play_click();
                screen_dirty = true;
            } else if (mouse_x >= 42 && mouse_x < 228) {
                /* Window switcher buttons: 60px wide each */
                uint8_t idx = (uint8_t)((mouse_x - 42) / 62);
                if (idx < NUM_WINS && wins[idx].open) {
                    if (focused_win == (int8_t)idx && !wins[idx].minimized) {
                        wins[idx].minimized = true;
                        wm_pick_top_focus();
                    } else {
                        wm_open_focus(idx);
                    }
                    play_click();
                    screen_dirty = true;
                }
            } else if (mouse_x >= 254 && mouse_x < 276) {
                /* Quick theme swatch in tray */
                apply_theme((uint8_t)((cur_theme + 1u) & 3u));
                play_click();
            }
            prev_mx = mouse_x; prev_my = mouse_y; prev_mbtn = mouse_btn;
            return;
        }

        /* 3. Window hit test */
        hit = hit_test_window(mouse_x, mouse_y);
        if (hit >= 0) {
            Window *w = &wins[hit];
            wm_raise((uint8_t)hit);

            /* Title bar region */
            if (mouse_y < w->y + TITLE_H) {
                int16_t bx_close = w->x + w->w - 12;
                int16_t bx_max   = w->x + w->w - 24;
                int16_t bx_min   = w->resizable ? (w->x + w->w - 36) : bx_max;

                if (mouse_x >= bx_close && mouse_x < bx_close + 10) {
                    w->open = false;
                    w->minimized = false;
                    wm_pick_top_focus();
                    play_click();
                } else if (w->resizable && mouse_x >= bx_max && mouse_x < bx_max + 10) {
                    wm_toggle_maximize((uint8_t)hit);
                    play_click();
                } else if (mouse_x >= bx_min && mouse_x < bx_min + 10) {
                    w->minimized = true;
                    wm_pick_top_focus();
                    play_click();
                } else {
                    /* Start titlebar drag */
                    drag_mode = DRAG_MOVE;
                    drag_win = (uint8_t)hit;
                    drag_off_x = mouse_x - w->x;
                    drag_off_y = mouse_y - w->y;
                }
                screen_dirty = true;
            } else if (w->resizable &&
                       mouse_x >= w->x + w->w - 10 && mouse_y >= w->y + w->h - 10) {
                /* Bottom-right resize grip */
                drag_mode = DRAG_RESIZE_BR;
                drag_win = (uint8_t)hit;
                drag_off_x = mouse_x;
                drag_off_y = mouse_y;
                drag_orig_w = w->w;
                drag_orig_h = w->h;
            } else if (w->resizable && mouse_x >= w->x + w->w - 3) {
                /* Right edge resize */
                drag_mode = DRAG_RESIZE_R;
                drag_win = (uint8_t)hit;
                drag_off_x = mouse_x;
                drag_orig_w = w->w;
            } else if (w->resizable && mouse_y >= w->y + w->h - 3) {
                /* Bottom edge resize */
                drag_mode = DRAG_RESIZE_B;
                drag_win = (uint8_t)hit;
                drag_off_y = mouse_y;
                drag_orig_h = w->h;
            } else if (hit == (int8_t)WIN_TERM) {
                /* Terminal scrollbar interaction */
                int16_t sbx = w->x + w->w - 11;
                if (mouse_x >= sbx && mouse_x < w->x + w->w - 2) {
                    int16_t sb_top = w->y + TITLE_H + 2;
                    int16_t sb_bot = w->y + w->h - 12;
                    if (mouse_y < sb_top + 9) {
                        uint16_t ms = term_max_scroll();
                        if (term_scroll < ms) term_scroll++;
                        play_click();
                    } else if (mouse_y >= sb_bot - 9 && mouse_y < sb_bot) {
                        if (term_scroll > 0u) term_scroll--;
                        play_click();
                    } else if (mouse_y >= sb_top + 9 && mouse_y < sb_bot - 9) {
                        drag_mode = DRAG_SCROLLBAR;
                        drag_win = WIN_TERM;
                    }
                    screen_dirty = true;
                }
            } else if (hit == (int8_t)WIN_PAINT) {
                /* Paint toolbar (color swatches + brush + CLR) or canvas */
                int16_t tb_y = w->y + TITLE_H + 3;
                int16_t cv_x = w->x + 6;
                int16_t cv_y = w->y + TITLE_H + 18;
                if (mouse_y >= tb_y && mouse_y < tb_y + 12) {
                    int16_t rel_x = mouse_x - (w->x + 4);
                    if (rel_x >= 0 && rel_x < (int16_t)(PAINT_PAL_N * 8u)) {
                        paint_color = paint_palette[rel_x >> 3];
                        play_click();
                        screen_dirty = true;
                    } else if (mouse_x >= w->x + 102 && mouse_x < w->x + 128) {
                        paint_clear(COL_TERM_BG);
                        play_click();
                        screen_dirty = true;
                    }
                } else if (pt_in_rect(mouse_x, mouse_y, cv_x, cv_y, PAINT_W, PAINT_H)) {
                    int16_t cx = mouse_x - cv_x;
                    int16_t cy = mouse_y - cv_y;
                    paint_dab(cx, cy, paint_color);
                    paint_last_x = cx;
                    paint_last_y = cy;
                    drag_mode = DRAG_PAINT_L;
                    drag_win = WIN_PAINT;
                    screen_dirty = true;
                }
            }
        } else {
            /* 4. Desktop icon clicks along left column (x = 4..38) */
            uint8_t ic;
            bool hit_icon = false;
            for (ic = 0u; ic < NUM_ICONS; ic++) {
                int16_t iy = 8 + (int16_t)ic * 34;
                if (pt_in_rect(mouse_x, mouse_y, 4, iy, 36, 28)) {
                    hit_icon = true;
                    play_click();
                    if (ic == 0u) wm_open_focus(WIN_TERM);
                    else if (ic == 1u) wm_open_focus(WIN_PAINT);
                    else if (ic == 2u) wm_open_focus(WIN_IOMON);
                    else apply_theme((uint8_t)((cur_theme + 1u) & 3u));
                    break;
                }
            }
            if (!hit_icon) {
                focused_win = -1;
                screen_dirty = true;
            }
        }
    }

    /* Right click handling */
    if (btn_down & C16_MOUSE_RIGHT) {
        hit = hit_test_window(mouse_x, mouse_y);
        if (hit == (int8_t)WIN_PAINT) {
            Window *w = &wins[WIN_PAINT];
            int16_t cv_x = w->x + 6;
            int16_t cv_y = w->y + TITLE_H + 18;
            wm_raise(WIN_PAINT);
            if (pt_in_rect(mouse_x, mouse_y, cv_x, cv_y, PAINT_W, PAINT_H)) {
                int16_t cx = mouse_x - cv_x;
                int16_t cy = mouse_y - cv_y;
                paint_dab(cx, cy, COL_TERM_BG);
                paint_last_x = cx;
                paint_last_y = cy;
                drag_mode = DRAG_PAINT_R;
                drag_win = WIN_PAINT;
                screen_dirty = true;
            }
        } else if (hit < 0 && mouse_y < DESK_H) {
            /* Open desktop context menu at cursor */
            int16_t mh = (int16_t)(MENU_ITEMS * 11u + 4u);
            menu_x = mouse_x & ~1;
            menu_y = mouse_y;
            if (menu_x + 88 > SCREEN_W) menu_x = (SCREEN_W - 88) & ~1;
            if (menu_y + mh > DESK_H)   menu_y = DESK_H - mh;
            active_menu = MENU_CONTEXT;
            play_click();
            screen_dirty = true;
        } else {
            active_menu = MENU_NONE;
            screen_dirty = true;
        }
    }

    prev_mx = mouse_x;
    prev_my = mouse_y;
    prev_mbtn = mouse_btn;
}

/* =========================================================================
 * Rendering Routines (Target: < 10,000 cycles/frame for locked 60 FPS!)
 * ========================================================================= */
static void draw_desktop_icons(void) {
    static const uint8_t *const icon_sprs[NUM_ICONS] = {
        icon_term, icon_paint, icon_iomon, icon_theme
    };
    bool desk_free = (active_menu == MENU_NONE && drag_mode == DRAG_NONE &&
                      mouse_x < 44 && hit_test_window(mouse_x, mouse_y) < 0);
    uint8_t i;
    for (i = 0u; i < NUM_ICONS; i++) {
        int16_t iy = 8 + (int16_t)i * 34;
        bool hover = (desk_free && pt_in_rect(mouse_x, mouse_y, 4, iy, 36, 28));
        if (hover) {
            fill_rect(4, iy - 2, 36, 28, COL_TITLE_ACT);
        }
        c16_spr(8, 16);
        c16_drw(14, iy, icon_sprs[i]);
        /* Drop-shadowed label */
        {
            uint16_t len = (uint16_t)strlen(icon_labels[i]);
            int16_t lx = 22 - (int16_t)(len * 3u);
            draw_text(lx + 1, iy + 18, icon_labels[i], TC_DARK);
            draw_text(lx,     iy + 17, icon_labels[i], hover ? TC_YELLOW : TC_WHITE);
        }
    }
}

static void draw_window_frame(uint8_t id) {
    Window *w = &wins[id];
    bool active = (focused_win == (int8_t)id);
    uint8_t tb_col = active ? COL_TITLE_ACT : COL_TITLE_INA;
    int16_t bx_close = w->x + w->w - 12;
    int16_t bx_max   = w->x + w->w - 24;
    int16_t bx_min   = w->resizable ? (w->x + w->w - 36) : bx_max;

    /* Drop shadow */
    fill_rect(w->x + 2, w->y + w->h, w->w, 2, COL_BLACK);
    fill_rect(w->x + w->w, w->y + 2, 2, w->h, COL_BLACK);

    /* Main 3D window frame */
    draw_bevel_box(w->x, w->y, w->w, w->h, COL_FACE, false);

    /* Title bar */
    fill_rect(w->x + 2, w->y + 2, w->w - 4, TITLE_H - 2, tb_col);

    /* Title text (plus live cols x rows on Terminal, zero snprintf!) */
    if (id == WIN_TERM) {
        char tbuf[24];
        char *p = tbuf;
        const char *s = w->title;
        while (*s && p < tbuf + 12) *p++ = *s++;
        *p++ = ' ';
        p = fmt_u16(p, term_vis_cols());
        *p++ = 'x';
        p = fmt_u16(p, term_vis_rows());
        *p = '\0';
        {
            uint16_t maxc = (uint16_t)((w->w - 42) / 6);
            draw_text_n(w->x + 4, w->y + 3, tbuf, maxc, TC_WHITE);
        }
    } else {
        draw_text(w->x + 4, w->y + 3, w->title, TC_WHITE);
    }

    /* Minimize [_] button */
    draw_bevel_box(bx_min, w->y + 3, 10, 8, COL_FACE, false);
    draw_hline(bx_min + 2, w->y + 8, 6, COL_BLACK);

    /* Maximize [+] button (resizable windows only) */
    if (w->resizable) {
        draw_bevel_box(bx_max, w->y + 3, 10, 8, COL_FACE, false);
        draw_hline(bx_max + 2, w->y + 5, 6, COL_BLACK);
        draw_hline(bx_max + 2, w->y + 8, 6, COL_BLACK);
        draw_vline(bx_max + 2, w->y + 5, 4, COL_BLACK);
        draw_vline(bx_max + 7, w->y + 5, 4, COL_BLACK);
    }

    /* Close [X] button */
    draw_bevel_box(bx_close, w->y + 3, 10, 8, COL_RED, false);
    draw_char(bx_close + 2, w->y + 3, 'x', TC_WHITE);
}

static void draw_term_window(void) {
    Window *w = &wins[WIN_TERM];
    int16_t cx = w->x + 3;
    int16_t cy = w->y + TITLE_H + 2;
    int16_t cw = w->w - 14;
    int16_t ch = w->h - TITLE_H - 5;
    uint16_t vcols = term_vis_cols();
    uint16_t vrows = term_vis_rows();
    uint16_t out_rows = (vrows > 1u) ? (uint16_t)(vrows - 1u) : 0u;
    uint16_t stored = (term_total < TERM_HIST) ? term_total : TERM_HIST;
    uint16_t visible_hist;
    uint16_t first_idx;
    uint16_t r;

    draw_window_frame(WIN_TERM);

    /* Sunken dark terminal viewport */
    draw_bevel_box(cx - 1, cy - 1, cw + 2, ch + 2, COL_TERM_BG, true);

    /* Draw scrollback text rows */
    term_clamp_scroll();
    visible_hist = (stored > term_scroll) ? (uint16_t)(stored - term_scroll) : 0u;
    if (visible_hist > out_rows) visible_hist = out_rows;
    first_idx = term_total - term_scroll - visible_hist;

    for (r = 0u; r < visible_hist; r++) {
        uint16_t slot = (first_idx + r) & (TERM_HIST - 1u);
        uint16_t len = term_lens[slot];
        if (len > vcols) len = vcols;
        if (len > 0u) {
            draw_text_len(cx + 1, cy + 1 + (int16_t)(r * 8u), term_lines[slot], len, term_colors[slot]);
        }
    }

    /* Draw interactive prompt + input line at bottom */
    {
        int16_t py = cy + 1 + (int16_t)(out_rows * 8u);
        uint16_t avail = (vcols > 5u) ? (uint16_t)(vcols - 5u) : 1u;
        uint16_t view_off = 0u;
        if (input_pos >= avail) {
            view_off = (uint16_t)(input_pos - avail + 1u);
        }
        draw_text_n(cx + 1, py, "c16>", 4u, TC_CYAN);
        draw_text_n(cx + 1 + 30, py, input_buf + view_off, avail, TC_WHITE);

        /* Blinking cursor when terminal is focused */
        if (focused_win == (int8_t)WIN_TERM && ((frame_count & 0x20u) == 0u)) {
            int16_t cur_x = cx + 1 + 30 + (int16_t)((input_pos - view_off) * 6u);
            if (cur_x + 6 <= cx + cw) {
                fill_rect(cur_x, py + 6, 6, 2, COL_CYAN);
            }
        }
    }

    /* Scrollbar along right edge */
    {
        int16_t sbx = w->x + w->w - 11;
        int16_t sb_top = w->y + TITLE_H + 1;
        int16_t sb_bot = w->y + w->h - 11;
        int16_t track_y = sb_top + 9;
        int16_t track_h = sb_bot - 9 - track_y;

        /* Track */
        if (track_h > 0) {
            fill_rect(sbx, track_y, 8, track_h, COL_DARK);
        }
        /* Up button */
        draw_bevel_box(sbx, sb_top, 8, 9, COL_FACE, false);
        draw_char(sbx + 2, sb_top + 1, '^', TC_DARK);
        /* Down button */
        draw_bevel_box(sbx, sb_bot - 9, 8, 9, COL_FACE, false);
        draw_char(sbx + 2, sb_bot - 8, 'v', TC_DARK);

        /* Thumb */
        if (track_h > 6) {
            uint16_t ms = term_max_scroll();
            int16_t th = track_h;
            int16_t ty = track_y;
            if (ms > 0u) {
                th = (int16_t)(((uint16_t)out_rows * (uint16_t)track_h) / (uint16_t)stored);
                if (th < 8) th = 8;
                if (th > track_h) th = track_h;
                ty = track_y + (int16_t)(((uint16_t)(ms - term_scroll) * (uint16_t)(track_h - th)) / ms);
            }
            draw_bevel_box(sbx, ty, 8, th, COL_FACE, false);
        }

        /* Bottom-right diagonal resize grip */
        draw_bevel_box(sbx, sb_bot, 9, 9, COL_FACE, false);
        draw_hline(sbx + 5, sb_bot + 2, 2, COL_DARK);
        draw_hline(sbx + 3, sb_bot + 4, 4, COL_DARK);
        draw_hline(sbx + 1, sb_bot + 6, 6, COL_DARK);
    }
}

static void draw_paint_window(void) {
    Window *w = &wins[WIN_PAINT];
    int16_t tb_y = w->y + TITLE_H + 3;
    int16_t cv_x = w->x + 6;
    int16_t cv_y = w->y + TITLE_H + 18;
    uint8_t i;

    draw_window_frame(WIN_PAINT);

    /* Palette swatch bar (batched single-SPR rects!) */
    c16_spr(48, 11);
    c16_rect(w->x + 4, tb_y, COL_BLACK);
    c16_spr(4, 11);
    for (i = 0u; i < PAINT_PAL_N; i++) {
        if (paint_palette[i] == paint_color) {
            c16_rect(w->x + 4 + (int16_t)(i * 8u), tb_y, COL_WHITE);
            break;
        }
    }
    c16_spr(3, 9);
    for (i = 0u; i < PAINT_PAL_N; i++) {
        c16_rect(w->x + 5 + (int16_t)(i * 8u), tb_y + 1, paint_palette[i]);
    }

    /* [CLR] button */
    draw_bevel_box(w->x + 102, tb_y, 26, 11, COL_FACE, false);
    draw_text(w->x + 106, tb_y + 2, "CLR", TC_DARK);

    /* Sunken border + 120x72 canvas in ONE hardware DRW! */
    draw_bevel_box(cv_x - 2, cv_y - 2, PAINT_W + 4, PAINT_H + 4, COL_BLACK, true);
    c16_spr(PAINT_W_B, PAINT_H);
    c16_drw(cv_x, cv_y, paint_buf);

    /* Tiny footer hint (zero snprintf) */
    {
        char fbuf[16];
        strcpy(fbuf, "L:Drw R:Ers B:");
        fbuf[14] = (char)('0' + paint_brush);
        fbuf[15] = '\0';
        draw_text(w->x + 6, cv_y + PAINT_H + 3, fbuf, TC_DARK);
    }
}

static void draw_iomon_window(void) {
    Window *w = &wins[WIN_IOMON];
    int16_t ix = w->x + 4;
    int16_t iy = w->y + TITLE_H + 3;
    char buf[16];
    char *p;
    uint8_t i;

    draw_window_frame(WIN_IOMON);

    /* Dark recessed telemetry screen */
    draw_bevel_box(ix, iy, w->w - 8, w->h - TITLE_H - 6, COL_TERM_BG, true);

    /* Line 1: Mouse X, Y + Pad 2 hex byte */
    p = buf;
    *p++ = 'X'; *p++ = 'Y'; *p++ = ':';
    p = fmt_u3_pad(p, (uint16_t)mouse_x);
    *p++ = ',';
    p = fmt_u3_pad(p, (uint16_t)mouse_y);
    *p = '\0';
    draw_text(ix + 3, iy + 2, buf, TC_CYAN);

    buf[0] = 'P'; buf[1] = '2'; buf[2] = ':';
    buf[3] = hex_digits[pad2_cur >> 4];
    buf[4] = hex_digits[pad2_cur & 0x0Fu];
    buf[5] = '\0';
    draw_text(ix + 86, iy + 2, buf, pad2_cur ? TC_YELLOW : TC_WHITE);

    /* Line 2: Mouse button pills [L][M][R] + Wheel indicator */
    {
        int16_t by = iy + 12;
        bool bl = (mouse_btn & C16_MOUSE_LEFT) != 0u;
        bool bm = (mouse_btn & C16_MOUSE_MIDDLE) != 0u;
        bool br = (mouse_btn & C16_MOUSE_RIGHT) != 0u;
        c16_spr(7, 9);
        c16_rect(ix + 3,  by, bl ? COL_GREEN : COL_DARK);
        c16_rect(ix + 19, by, bm ? COL_YELLOW : COL_DARK);
        c16_rect(ix + 35, by, br ? COL_RED : COL_DARK);
        draw_char(ix + 7,  by + 1, 'L', bl ? TC_DARK : TC_WHITE);
        draw_char(ix + 23, by + 1, 'M', bm ? TC_DARK : TC_WHITE);
        draw_char(ix + 39, by + 1, 'R', TC_WHITE);

        p = buf;
        *p++ = 'W'; *p++ = 'H'; *p++ = 'L'; *p++ = ':';
        if (last_wheel_vis < 0) {
            *p++ = '-';
            p = fmt_u16(p, (uint16_t)(-last_wheel_vis));
        } else {
            *p++ = '+';
            p = fmt_u16(p, (uint16_t)last_wheel_vis);
        }
        *p = '\0';
        draw_text(ix + 54, by + 1, buf, (last_wheel_vis != 0) ? TC_YELLOW : TC_WHITE);
    }

    /* Line 3: Modifier pills: CTRL SHFT ALT META (batched SPR!) */
    {
        int16_t my = iy + 23;
        static const char *const mlbl[4] = { "CTL", "SHF", "ALT", "MET" };
        static const uint8_t mbits[4] = {
            C16_MOD_CTRL, C16_MOD_SHIFT, C16_MOD_ALT, C16_MOD_META
        };
        c16_spr(13, 9);
        for (i = 0u; i < 4u; i++) {
            c16_rect(ix + 3 + (int16_t)(i * 29u), my, (mods_cur & mbits[i]) ? COL_CYAN : COL_DARK);
        }
        for (i = 0u; i < 4u; i++) {
            bool on = (mods_cur & mbits[i]) != 0u;
            draw_text(ix + 7 + (int16_t)(i * 29u), my + 1, mlbl[i], on ? TC_DARK : TC_WHITE);
        }
    }

    /* Line 4: Gamepad 1 (0xFFF0) live buttons: U D L R SL ST A B */
    {
        int16_t py = iy + 34;
        static const int16_t px_off[8] = { 16, 28, 40, 52, 64, 80, 96, 108 };
        static const char pchar[6] = { 'U', 'D', 'L', 'R', 'A', 'B' };
        static const uint8_t pbit1[6] = {
            C16_BTN_UP, C16_BTN_DOWN, C16_BTN_LEFT, C16_BTN_RIGHT, C16_BTN_A, C16_BTN_B
        };
        static const uint8_t pidx1[6] = { 0u, 1u, 2u, 3u, 6u, 7u };
        bool b_sl = (pad1_cur & C16_BTN_SELECT) != 0u;
        bool b_st = (pad1_cur & C16_BTN_START) != 0u;

        draw_text(ix + 2, py + 1, "P1", pad1_cur ? TC_YELLOW : TC_CYAN);

        /* Six 10x9 pills: U D L R A B */
        c16_spr(5, 9);
        for (i = 0u; i < 6u; i++) {
            bool on = (pad1_cur & pbit1[i]) != 0u;
            uint8_t col = COL_DARK;
            if (on) col = (i < 4u) ? COL_GREEN : ((i == 4u) ? COL_RED : COL_ORANGE);
            c16_rect(ix + px_off[pidx1[i]], py, col);
        }
        /* Two 14x9 pills: SL ST */
        c16_spr(7, 9);
        c16_rect(ix + 64, py, b_sl ? COL_YELLOW : COL_DARK);
        c16_rect(ix + 80, py, b_st ? COL_YELLOW : COL_DARK);

        /* Labels */
        for (i = 0u; i < 6u; i++) {
            bool on = (pad1_cur & pbit1[i]) != 0u;
            uint8_t tc = (on && i != 4u) ? TC_DARK : TC_WHITE;
            draw_char(ix + px_off[pidx1[i]] + 2, py + 1, pchar[i], tc);
        }
        draw_text(ix + 65, py + 1, "SL", b_sl ? TC_DARK : TC_WHITE);
        draw_text(ix + 81, py + 1, "ST", b_st ? TC_DARK : TC_WHITE);
    }

    /* Line 5 & 6: 3-Key Rollover HID slots (0xFFF4..0xFFF6) */
    draw_text(ix + 3, iy + 46, "HID 3-Key Slots:", TC_YELLOW);
    c16_spr(18, 17);
    for (i = 0u; i < 3u; i++) {
        c16_rect(ix + 3 + (int16_t)(i * 39u), iy + 56, keys_cur[i] ? COL_TITLE_ACT : COL_DARK);
    }
    for (i = 0u; i < 3u; i++) {
        uint8_t k = keys_cur[i];
        char kname[6];
        int16_t kx = ix + 3 + (int16_t)(i * 39u);
        int16_t ky = iy + 56;
        buf[0] = hex_digits[k >> 4];
        buf[1] = hex_digits[k & 0x0Fu];
        buf[2] = '\0';
        draw_text(kx + 2, ky + 1, buf, k ? TC_YELLOW : TC_WHITE);
        hid_key_name(k, kname);
        draw_text(kx + 2, ky + 9, kname, TC_WHITE);
    }
}

static void draw_taskbar(void) {
    uint8_t i;
    char clock_buf[8];
    char *p;

    /* Taskbar base */
    fill_rect(0, DESK_H, SCREEN_W, TASKBAR_H, COL_FACE);
    draw_hline(0, DESK_H, SCREEN_W, COL_LIGHT);

    /* [C16] Start button */
    draw_bevel_box(2, DESK_H + 2, 36, 14, COL_FACE, active_menu == MENU_START);
    fill_rect(4, DESK_H + 4, 6, 10, COL_TITLE_ACT);
    draw_text(13, DESK_H + 5, "C16", TC_DARK);

    /* Open window taskbar buttons */
    for (i = 0u; i < NUM_WINS; i++) {
        if (!wins[i].open) continue;
        {
            int16_t bx = 42 + (int16_t)(i * 62u);
            bool act = (focused_win == (int8_t)i && !wins[i].minimized);
            draw_bevel_box(bx, DESK_H + 2, 60, 14, act ? COL_LIGHT : COL_FACE, act);
            draw_text_n(bx + 4, DESK_H + 5, wins[i].title, 8u, TC_DARK);
        }
    }

    /* Quick Theme Swatch + Uptime Tray */
    draw_bevel_box(254, DESK_H + 2, 22, 14, COL_FACE, false);
    fill_rect(256, DESK_H + 4, 8, 10, COL_TITLE_ACT);
    fill_rect(264, DESK_H + 4, 10, 10, COL_GREEN);

    draw_bevel_box(278, DESK_H + 2, 40, 14, COL_FACE, true);
    p = fmt_u2(clock_buf, (uint16_t)(uptime_min % 100u));
    *p++ = ':';
    p = fmt_u2(p, (uint16_t)uptime_sec);
    *p = '\0';
    draw_text(283, DESK_H + 5, clock_buf, TC_DARK);
}

static void draw_popup_menu(void) {
    int16_t mh;
    uint8_t i;
    if (active_menu == MENU_NONE) return;
    mh = (int16_t)(MENU_ITEMS * 11u + 4u);

    fill_rect(menu_x + 2, menu_y + mh, 88, 2, COL_BLACK);
    fill_rect(menu_x + 88, menu_y + 2, 2, mh, COL_BLACK);
    draw_bevel_box(menu_x, menu_y, 88, mh, COL_FACE, false);

    for (i = 0u; i < MENU_ITEMS; i++) {
        int16_t iy = menu_y + 2 + (int16_t)(i * 11u);
        bool hover = pt_in_rect(mouse_x, mouse_y, menu_x + 2, iy, 84, 11);
        if (hover) {
            fill_rect(menu_x + 2, iy, 84, 11, COL_TITLE_ACT);
        }
        draw_text(menu_x + 6, iy + 2, menu_labels[i], hover ? TC_WHITE : TC_DARK);
    }
}

static uint8_t choose_cursor_shape(void) {
    int8_t hit;
    if (drag_mode == DRAG_RESIZE_BR || drag_mode == DRAG_RESIZE_R || drag_mode == DRAG_RESIZE_B) {
        return CUR_RESIZE;
    }
    if (drag_mode == DRAG_PAINT_L || drag_mode == DRAG_PAINT_R) {
        return CUR_CROSS;
    }
    if (active_menu != MENU_NONE || mouse_y >= DESK_H) {
        return CUR_ARROW;
    }
    hit = hit_test_window(mouse_x, mouse_y);
    if (hit == (int8_t)WIN_TERM) {
        Window *w = &wins[WIN_TERM];
        if ((mouse_x >= w->x + w->w - 10 && mouse_y >= w->y + w->h - 10) ||
            mouse_x >= w->x + w->w - 3 || mouse_y >= w->y + w->h - 3) {
            return CUR_RESIZE;
        }
    } else if (hit == (int8_t)WIN_PAINT) {
        Window *w = &wins[WIN_PAINT];
        if (pt_in_rect(mouse_x, mouse_y, w->x + 6, w->y + TITLE_H + 18, PAINT_W, PAINT_H)) {
            return CUR_CROSS;
        }
    }
    return CUR_ARROW;
}

static void draw_mouse_cursor(void) {
    uint8_t shape = choose_cursor_shape();
    if (shape == CUR_RESIZE) {
        c16_spr(4, 8);
        c16_drw(mouse_x - 3, mouse_y - 3, cursor_resize);
    } else if (shape == CUR_CROSS) {
        c16_spr(4, 8);
        c16_drw(mouse_x - 3, mouse_y - 3, cursor_cross);
    } else {
        c16_spr(4, 12);
        c16_drw(mouse_x, mouse_y, cursor_arrow);
    }
}

static void render_desktop(void) {
    uint8_t i;

    c16_cls();
    c16_bgc(COL_BG);

    /* Subtle desktop watermark in top-right */
    draw_text(255, 5, "CHIP-OS 16", TC_DARK);
    draw_text(254, 4, "CHIP-OS 16", TC_WHITE);

    draw_desktop_icons();

    /* Draw open, non-minimized windows back-to-front */
    for (i = 0u; i < NUM_WINS; i++) {
        uint8_t id = z_order[i];
        if (!wins[id].open || wins[id].minimized) continue;
        if (id == WIN_TERM)       draw_term_window();
        else if (id == WIN_PAINT) draw_paint_window();
        else if (id == WIN_IOMON) draw_iomon_window();
    }

    draw_taskbar();
    draw_popup_menu();
    draw_mouse_cursor();
}

/* =========================================================================
 * Main Entry Point
 * ========================================================================= */
int main(void) {
    bake_gfx_tables();
    paint_seed_art();
    wm_reset_layout();
    apply_theme(0u);

    /* Seed welcome banner in Terminal (fits cleanly in 31 cols!) */
    term_push_line("CHIP-OS 16 (DESK-16) Ready.", TC_YELLOW);
    term_push_line("Type 'help' + Enter for cmds.", term_def_color);
    term_push_line("Drag title/corner: move/size.", TC_CYAN);
    term_push_line("Click icons or right-click!", TC_WHITE);

    /* Subtle boot chime */
    play_sfx(523, 60, C16_WAVE_TRIANGLE, 6);

    for (;;) {
        c16_vblnk();
        frame_count++;

        /* Update 60Hz uptime clock */
        uptime_sub++;
        if (uptime_sub >= 60u) {
            uptime_sub = 0u;
            uptime_sec++;
            if (uptime_sec >= 60u) {
                uptime_sec = 0u;
                uptime_min++;
            }
            screen_dirty = true;
        }

        /* Terminal cursor blink transition every 32 frames */
        if ((frame_count & 0x1Fu) == 0u &&
            focused_win == (int8_t)WIN_TERM &&
            wins[WIN_TERM].open && !wins[WIN_TERM].minimized) {
            screen_dirty = true;
        }

        poll_keyboard();
        handle_mouse();

        if (screen_dirty) {
            render_desktop();
            screen_dirty = false;
        }
    }

    return 0;
}
