#ifndef _STDINT_H
#define _STDINT_H

typedef signed char        int8_t;
typedef unsigned char      uint8_t;
typedef signed short       int16_t;
typedef unsigned short     uint16_t;

typedef int8_t             int_least8_t;
typedef uint8_t            uint_least8_t;
typedef int16_t            int_least16_t;
typedef uint16_t           uint_least16_t;

typedef int8_t             int_fast8_t;
typedef uint8_t            uint_fast8_t;
typedef int16_t            int_fast16_t;
typedef uint16_t           uint_fast16_t;

typedef int16_t            intptr_t;
typedef uint16_t           uintptr_t;
typedef int16_t            intmax_t;
typedef uint16_t           uintmax_t;

#define INT8_MIN           (-127 - 1)
#define INT8_MAX           127
#define UINT8_MAX          255u

#define INT16_MIN          (-32767 - 1)
#define INT16_MAX          32767
#define UINT16_MAX         65535u

#define INTPTR_MIN         INT16_MIN
#define INTPTR_MAX         INT16_MAX
#define UINTPTR_MAX        UINT16_MAX
#define SIZE_MAX           UINT16_MAX
#define PTRDIFF_MIN        INT16_MIN
#define PTRDIFF_MAX        INT16_MAX

#define INT8_C(x)          (x)
#define UINT8_C(x)         (x ## u)
#define INT16_C(x)         (x)
#define UINT16_C(x)        (x ## u)

#endif
