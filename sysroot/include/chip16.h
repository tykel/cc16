#ifndef _CHIP16_H
#define _CHIP16_H

#include <stdint.h>
#include <stdbool.h>

/* Screen dimensions */
#define C16_SCREEN_W  320
#define C16_SCREEN_H  240

/* Controller button masks (0xFFF0..0xFFF1 / 0xFFF2..0xFFF3) */
#define C16_BTN_UP     (1u << 0)
#define C16_BTN_DOWN   (1u << 1)
#define C16_BTN_LEFT   (1u << 2)
#define C16_BTN_RIGHT  (1u << 3)
#define C16_BTN_SELECT (1u << 4)
#define C16_BTN_START  (1u << 5)
#define C16_BTN_A      (1u << 6)
#define C16_BTN_B      (1u << 7)

/* Keyboard modifier masks (0xFFF7) */
#define C16_MOD_CTRL   (1u << 0)
#define C16_MOD_SHIFT  (1u << 1)
#define C16_MOD_ALT    (1u << 2)
#define C16_MOD_META   (1u << 3)

/* Mouse button masks (0xFFFC) */
#define C16_MOUSE_LEFT   (1u << 0)
#define C16_MOUSE_RIGHT  (1u << 1)
#define C16_MOUSE_MIDDLE (1u << 2)

/* Sound wave types for SNG */
#define C16_WAVE_TRIANGLE 0
#define C16_WAVE_SAWTOOTH 1
#define C16_WAVE_PULSE    2
#define C16_WAVE_NOISE    3

/* Pack SNG arguments: AD = (atk << 4) | dec, VTSR = (vol << 12) | (type << 8) | (sus << 4) | rls */
#define C16_SNG_AD(atk, dec)                 ((((atk) & 0x0f) << 4) | ((dec) & 0x0f))
#define C16_SNG_VTSR(vol, wave, sus, rls)    ((((vol) & 0x0f) << 12) | (((wave) & 0x0f) << 8) | (((sus) & 0x0f) << 4) | ((rls) & 0x0f))

/* Chip16 v2.0 VM instruction wrappers
 * Compile-time constants emit compact 0x encodings; runtime expressions use v2.0 Fx register encodings. */
#define c16_nop()                      __c16_nop()
#define c16_cls()                      __c16_cls()
#define c16_vblnk()                    __c16_vblnk()
#define c16_bgc(color)                 __c16_bgc(color)
#define c16_spr(w_bytes, h_pixels)     __c16_spr((w_bytes), (h_pixels))
#define c16_drw(x, y, sprite_ptr)      __c16_drw((x), (y), (sprite_ptr))
#define c16_rect(x, y, color)          __c16_rect((x), (y), (color))
#define c16_flip(h, v)                 __c16_flip((h), (v))
#define c16_rnd(max_val)               __c16_rnd(max_val)
#define c16_pal(pal_ptr)               __c16_pal(pal_ptr)
#define c16_snd0()                     __c16_snd0()
#define c16_snd0c()                    __c16_snd0c()
#define c16_snd1(ms)                   __c16_snd1(ms)
#define c16_snd2(ms)                   __c16_snd2(ms)
#define c16_snd3(ms)                   __c16_snd3(ms)
#define c16_snp(freq_hz, ms)           __c16_snp((freq_hz), (ms))
#define c16_sng(ad, vtsr)              __c16_sng((ad), (vtsr))
#define c16_snc(channel)               __c16_snc(channel)

/* Hardware MMIO input ports (VBLANK-latched, Chip16 v2.0) */
static inline uint16_t c16_pad1(void) {
    return *(volatile uint16_t *)0xFFF0u;
}

static inline uint16_t c16_pad2(void) {
    return *(volatile uint16_t *)0xFFF2u;
}

/* Held USB HID Usage Page 0x07 key slots (0xFFF4..0xFFF6, 3-key rollover) */
static inline uint8_t c16_key(void) {
    return *(volatile uint8_t *)0xFFF4u;
}

static inline uint8_t c16_key0(void) {
    return *(volatile uint8_t *)0xFFF4u;
}

static inline uint8_t c16_key1(void) {
    return *(volatile uint8_t *)0xFFF5u;
}

static inline uint8_t c16_key2(void) {
    return *(volatile uint8_t *)0xFFF6u;
}

static inline uint8_t c16_key_slot(uint8_t idx) {
    if (idx >= 3u) return 0u;
    return ((volatile uint8_t *)0xFFF4u)[idx];
}

static inline uint8_t c16_key_mods(void) {
    return *(volatile uint8_t *)0xFFF7u;
}

static inline uint16_t c16_mouse_x(void) {
    return *(volatile uint16_t *)0xFFF8u;
}

static inline uint16_t c16_mouse_y(void) {
    return *(volatile uint16_t *)0xFFFAu;
}

static inline uint8_t c16_mouse_buttons(void) {
    return *(volatile uint8_t *)0xFFFCu;
}

static inline int8_t c16_mouse_wheel(void) {
    return *(volatile int8_t *)0xFFFDu;
}

#endif
