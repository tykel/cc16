#include <stdio.h>
#include <stdarg.h>
#include <stdint.h>
#include <string.h>

typedef struct {
    char *buf;
    size_t cap;
    size_t len;
} OutBuf;

static void out_putc(OutBuf *o, char c) {
    if (o->cap > 0 && o->len + 1u < o->cap) {
        o->buf[o->len] = c;
    }
    o->len++;
}

static void out_pad(OutBuf *o, char ch, int n) {
    while (n-- > 0) {
        out_putc(o, ch);
    }
}

static void format_uint(OutBuf *o, uint16_t val, uint16_t base, int upper,
                        char sign_ch, int left_align, int zero_pad,
                        int width, int prec) {
    char tmp[8];
    int digits = 0;
    const char *alphabet = upper ? "0123456789ABCDEF" : "0123456789abcdef";

    if (val == 0) {
        if (prec != 0) {
            tmp[digits++] = '0';
        }
    } else {
        while (val != 0) {
            tmp[digits++] = alphabet[val % base];
            val /= base;
        }
    }

    int extra_zeros = (prec > digits) ? (prec - digits) : 0;
    int sign_len = sign_ch ? 1 : 0;
    int body_len = sign_len + extra_zeros + digits;
    int pad = (width > body_len) ? (width - body_len) : 0;

    if (!left_align && (!zero_pad || prec >= 0)) {
        out_pad(o, ' ', pad);
    }
    if (sign_ch) {
        out_putc(o, sign_ch);
    }
    if (!left_align && zero_pad && prec < 0) {
        out_pad(o, '0', pad);
    }
    out_pad(o, '0', extra_zeros);
    while (digits-- > 0) {
        out_putc(o, tmp[digits]);
    }
    if (left_align) {
        out_pad(o, ' ', pad);
    }
}

int vsnprintf(char *buf, size_t size, const char *fmt, va_list ap) {
    OutBuf o;
    o.buf = buf;
    o.cap = size;
    o.len = 0;

    while (*fmt != '\0') {
        if (*fmt != '%') {
            out_putc(&o, *fmt++);
            continue;
        }
        fmt++;
        if (*fmt == '%') {
            out_putc(&o, '%');
            fmt++;
            continue;
        }

        /* Flags */
        int left_align = 0;
        int zero_pad = 0;
        int plus_sign = 0;
        int space_sign = 0;
        for (;;) {
            if (*fmt == '-') {
                left_align = 1;
                fmt++;
            } else if (*fmt == '0') {
                zero_pad = 1;
                fmt++;
            } else if (*fmt == '+') {
                plus_sign = 1;
                fmt++;
            } else if (*fmt == ' ') {
                space_sign = 1;
                fmt++;
            } else {
                break;
            }
        }

        /* Width */
        int width = 0;
        if (*fmt == '*') {
            width = va_arg(ap, int);
            if (width < 0) {
                left_align = 1;
                width = -width;
            }
            fmt++;
        } else {
            while (*fmt >= '0' && *fmt <= '9') {
                width = width * 10 + (*fmt - '0');
                fmt++;
            }
        }

        /* Precision */
        int prec = -1;
        if (*fmt == '.') {
            fmt++;
            prec = 0;
            if (*fmt == '*') {
                prec = va_arg(ap, int);
                fmt++;
            } else {
                while (*fmt >= '0' && *fmt <= '9') {
                    prec = prec * 10 + (*fmt - '0');
                    fmt++;
                }
            }
        }

        /* Optional 'h' / 'hh' length modifiers (all promote to 16-bit int in varargs) */
        if (*fmt == 'h') {
            fmt++;
            if (*fmt == 'h') {
                fmt++;
            }
        }

        char spec = *fmt;
        if (spec == '\0') {
            break;
        }
        fmt++;

        switch (spec) {
            case 'd':
            case 'i': {
                int v = va_arg(ap, int);
                char sign_ch = 0;
                uint16_t uv;
                if (v < 0) {
                    sign_ch = '-';
                    uv = (uint16_t)(-(v + 1)) + 1u;
                } else {
                    if (plus_sign) {
                        sign_ch = '+';
                    } else if (space_sign) {
                        sign_ch = ' ';
                    }
                    uv = (uint16_t)v;
                }
                format_uint(&o, uv, 10u, 0, sign_ch, left_align, zero_pad, width, prec);
                break;
            }
            case 'u': {
                uint16_t uv = va_arg(ap, unsigned int);
                format_uint(&o, uv, 10u, 0, 0, left_align, zero_pad, width, prec);
                break;
            }
            case 'x':
            case 'X': {
                uint16_t uv = va_arg(ap, unsigned int);
                format_uint(&o, uv, 16u, spec == 'X', 0, left_align, zero_pad, width, prec);
                break;
            }
            case 'o': {
                uint16_t uv = va_arg(ap, unsigned int);
                format_uint(&o, uv, 8u, 0, 0, left_align, zero_pad, width, prec);
                break;
            }
            case 'p': {
                uint16_t uv = (uint16_t)(uintptr_t)va_arg(ap, void *);
                out_putc(&o, '0');
                out_putc(&o, 'x');
                format_uint(&o, uv, 16u, 0, 0, 0, 1, 4, -1);
                break;
            }
            case 'c': {
                char c = (char)va_arg(ap, int);
                int pad = width > 1 ? width - 1 : 0;
                if (!left_align) {
                    out_pad(&o, ' ', pad);
                }
                out_putc(&o, c);
                if (left_align) {
                    out_pad(&o, ' ', pad);
                }
                break;
            }
            case 's': {
                const char *s = va_arg(ap, const char *);
                if (s == NULL) {
                    s = "(null)";
                }
                size_t slen = strlen(s);
                if (prec >= 0 && (size_t)prec < slen) {
                    slen = (size_t)prec;
                }
                int pad = (width > (int)slen) ? (width - (int)slen) : 0;
                if (!left_align) {
                    out_pad(&o, ' ', pad);
                }
                for (size_t i = 0; i < slen; i++) {
                    out_putc(&o, s[i]);
                }
                if (left_align) {
                    out_pad(&o, ' ', pad);
                }
                break;
            }
            default:
                out_putc(&o, '%');
                out_putc(&o, spec);
                break;
        }
    }

    if (size > 0) {
        size_t term = o.len < size ? o.len : (size - 1u);
        buf[term] = '\0';
    }
    return (int)o.len;
}

int snprintf(char *buf, size_t size, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(buf, size, fmt, ap);
    va_end(ap);
    return n;
}

int sprintf(char *buf, const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(buf, 0x7fffu, fmt, ap);
    va_end(ap);
    return n;
}
