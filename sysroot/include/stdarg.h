#ifndef _STDARG_H
#define _STDARG_H

typedef char *va_list;

#define va_start(ap, last) __builtin_va_start((ap), last)
#define va_arg(ap, type)   (*(type *)(((ap) += ((sizeof(type) + 1u) & ~1u)) - ((sizeof(type) + 1u) & ~1u)))
#define va_end(ap)         ((void)(ap))
#define va_copy(dst, src)  ((dst) = (src))

#endif
