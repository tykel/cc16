#include <chip16.h>
#include <stdint.h>

/* 4x24 paddle sprite (2 bytes wide x 24 rows, white color 0xF) */
static const uint8_t paddle_spr[48] = {
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
};

/* 4x4 ball sprite (2 bytes wide x 4 rows, yellow color 0x8) */
static const uint8_t ball_spr[8] = {
    0x88, 0x88,
    0x88, 0x88,
    0x88, 0x88,
    0x88, 0x88,
};

typedef struct {
    int16_t y;
    uint16_t score;
} Paddle;

typedef struct {
    int16_t x;
    int16_t y;
    int16_t vx;
    int16_t vy;
} Ball;

static int16_t clamp_paddle(int16_t y) {
    if (y < 4) return 4;
    if (y > C16_SCREEN_H - 28) return C16_SCREEN_H - 28;
    return y;
}

static void reset_ball(Ball *b, int16_t dir) {
    b->x = (C16_SCREEN_W / 2) - 2;
    b->y = (C16_SCREEN_H / 2) - 2;
    b->vx = dir * 2;
    b->vy = (c16_rnd(1) == 0) ? 2 : -2;
}

int main(void) {
    Paddle left  = { .y = 108, .score = 0 };
    Paddle right = { .y = 108, .score = 0 };
    Ball ball;
    reset_ball(&ball, 1);

    c16_snc(0);
    c16_sng(C16_SNG_AD(0, 2), C16_SNG_VTSR(12, C16_WAVE_PULSE, 8, 2));

    for (;;) {
        c16_vblnk();

        /* Player 1 controls left paddle */
        uint16_t p1 = c16_pad1();
        if (p1 & C16_BTN_UP)   left.y = clamp_paddle(left.y - 3);
        if (p1 & C16_BTN_DOWN) left.y = clamp_paddle(left.y + 3);

        /* Simple AI for right paddle */
        if (ball.y < right.y + 10) right.y = clamp_paddle(right.y - 2);
        else if (ball.y > right.y + 14) right.y = clamp_paddle(right.y + 2);

        /* Advance ball */
        ball.x += ball.vx;
        ball.y += ball.vy;

        if (ball.y <= 0 || ball.y >= C16_SCREEN_H - 4) {
            ball.vy = -ball.vy;
            c16_snd1(30);
        }

        if (ball.x < 0) {
            right.score++;
            c16_snd3(120);
            reset_ball(&ball, 1);
        } else if (ball.x > C16_SCREEN_W - 4) {
            left.score++;
            c16_snd3(120);
            reset_ball(&ball, -1);
        }

        /* Draw frame and use Chip16 hardware DRW C-flag for paddle collision! */
        c16_cls();
        c16_bgc(0x0b);
        c16_spr(2, 24);
        c16_drw(12, left.y, paddle_spr);
        c16_drw(C16_SCREEN_W - 16, right.y, paddle_spr);

        c16_spr(2, 4);
        if (c16_drw(ball.x, ball.y, ball_spr)) {
            ball.vx = -ball.vx;
            ball.x += ball.vx * 2;
            c16_snd2(40);
        }
    }
    return 0;
}
