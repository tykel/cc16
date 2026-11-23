#include <stdlib.h>

int abs(int x) {
    return x < 0 ? -x : x;
}

int atoi(const char *s) {
    int neg = 0;
    int val = 0;
    while (*s == ' ' || *s == '\t' || *s == '\n' || *s == '\r') {
        s++;
    }
    if (*s == '-') {
        neg = 1;
        s++;
    } else if (*s == '+') {
        s++;
    }
    while (*s >= '0' && *s <= '9') {
        val = val * 10 + (*s - '0');
        s++;
    }
    return neg ? -val : val;
}

static unsigned int rand_state = 1u;

void srand(unsigned int seed) {
    rand_state = seed ? seed : 1u;
}

int rand(void) {
    /* 16-bit Galois xorshift PRNG */
    unsigned int x = rand_state;
    x ^= x << 7;
    x ^= x >> 9;
    x ^= x << 8;
    rand_state = x;
    return (int)(x & 0x7fffu);
}
