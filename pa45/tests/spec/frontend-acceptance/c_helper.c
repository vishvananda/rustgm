#include <stdarg.h>
#include <stdint.h>

typedef struct {
    int32_t a;
    int64_t b;
} PairC;

PairC pa45_combine_pair(PairC p, int32_t scale) {
    PairC out;
    out.a = p.a * scale;
    out.b = p.b + (int64_t)p.a;
    return out;
}

int32_t pa45_sum_varargs(int32_t count, ...) {
    va_list ap;
    va_start(ap, count);
    int32_t total = 0;
    for (int32_t i = 0; i < count; ++i) {
        total += va_arg(ap, int32_t);
    }
    va_end(ap);
    return total;
}
