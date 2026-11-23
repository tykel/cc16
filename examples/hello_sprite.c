#include <chip16.h>
#include <stdio.h>

/* 8x8 smiley sprite (4 bytes per row, 4-bit color indices) */
static const uint8_t smiley_sprite[32] = {
    0x00, 0x88, 0x88, 0x00,
    0x08, 0x88, 0x88, 0x80,
    0x88, 0x18, 0x81, 0x88,
    0x88, 0x88, 0x88, 0x88,
    0x88, 0x88, 0x88, 0x88,
    0x88, 0x38, 0x83, 0x88,
    0x08, 0x83, 0x38, 0x80,
    0x00, 0x88, 0x88, 0x00,
};

static char status_buf[32];

int main(void) {
    int16_t x = 156;
    int16_t y = 116;
    uint16_t moves = 0;

    c16_spr(4, 8);
    c16_flip(0, 0);

    for (;;) {
        c16_vblnk();
        uint16_t pad = c16_pad1();
        if (pad & C16_BTN_LEFT)  { x -= 2; moves++; }
        if (pad & C16_BTN_RIGHT) { x += 2; moves++; }
        if (pad & C16_BTN_UP)    { y -= 2; moves++; }
        if (pad & C16_BTN_DOWN)  { y += 2; moves++; }

        if (x < 0) x = 0;
        if (x > C16_SCREEN_W - 8) x = C16_SCREEN_W - 8;
        if (y < 0) y = 0;
        if (y > C16_SCREEN_H - 8) y = C16_SCREEN_H - 8;

        snprintf(status_buf, sizeof(status_buf), "pos=(%d,%d) m=%u", x, y, moves);

        c16_cls();
        c16_bgc(0x0b);
        c16_drw(x, y, smiley_sprite);
    }
    return 0;
}
