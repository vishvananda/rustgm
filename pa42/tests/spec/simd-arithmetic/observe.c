#include <inttypes.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>

typedef float Floats __attribute__((vector_size(16)));
typedef int32_t Words __attribute__((vector_size(16)));
typedef double Doubles __attribute__((vector_size(16)));
typedef int64_t DoubleWords __attribute__((vector_size(16)));

extern Floats rg_float_arithmetic(Floats, Floats, Floats);
extern Words rg_wrapped_arithmetic(Words, Words, Words);
extern Words rg_const_words(void);
extern Floats rg_const_floats(void);
extern void rg_wide_sums(uint64_t *, const uint64_t *, const uint64_t *);
extern void rg_float_masks(Floats, Floats, Words (*)[6]);
extern DoubleWords rg_double_mask(Doubles, Doubles);
extern Words rg_signed_mask(Words, Words);
extern void rg_unsigned_mask(uint64_t *, const uint64_t *, const uint64_t *);
extern Words rg_const_mask(void);

static void floats(Floats lanes) {
    printf("%.2f %.2f %.2f %.2f\n", (double)lanes[0], (double)lanes[1],
           (double)lanes[2], (double)lanes[3]);
}

static void words(Words lanes) {
    printf("%" PRId32 " %" PRId32 " %" PRId32 " %" PRId32 "\n",
           lanes[0], lanes[1], lanes[2], lanes[3]);
}

static void masks(const uint64_t *a, const uint64_t *b) {
    Words lanes[6];
    rg_float_masks((Floats){__builtin_nanf(""), -0.0f, 1.0f, -2.0f},
                   (Floats){1.0f, 0.0f, 2.0f, -3.0f}, &lanes);
    for (unsigned i = 0; i < 6; ++i)
        words(lanes[i]);
    DoubleWords doubles = rg_double_mask((Doubles){__builtin_nan(""), -0.0},
                                         (Doubles){1.0, 0.0});
    printf("%" PRId64 " %" PRId64 "\n", doubles[0], doubles[1]);
    words(rg_signed_mask((Words){-1, 0, INT32_MIN, 1}, (Words){0, -1, 0, 1}));
    _Alignas(32) uint64_t unsigned_lanes[4];
    rg_unsigned_mask(unsigned_lanes, a, b);
    printf("%" PRIu64 " %" PRIu64 " %" PRIu64 " %" PRIu64 "\n",
           unsigned_lanes[0], unsigned_lanes[1], unsigned_lanes[2], unsigned_lanes[3]);
    words(rg_const_mask());
}

void rg_observe_arithmetic(void) {
    floats(rg_float_arithmetic((Floats){1.5f, -2.0f, 10.0f, 1.0f},
                                (Floats){2.0f, 0.5f, -1.0f, -2.0f},
                                (Floats){0.5f, 1.0f, 4.0f, 0.0f}));
    words(rg_wrapped_arithmetic((Words){INT32_MAX, 0, 9, 3},
                                (Words){1, 2, 3, -1}, (Words){0, 3, 10, 5}));
    words(rg_const_words());
    floats(rg_const_floats());
    _Alignas(32) const uint64_t a[4] = {UINT64_MAX, 2, 40, 1};
    _Alignas(32) const uint64_t b[4] = {1, 3, 2, UINT64_MAX};
    _Alignas(32) uint64_t out[4];
    rg_wide_sums(out, a, b);
    printf("%" PRIu64 " %" PRIu64 " %" PRIu64 " %" PRIu64 "\n",
           out[0], out[1], out[2], out[3]);
    masks(a, b);
}

/* The Rust oracle uses the same observer through a C entry point. */
__attribute__((weak)) int main(void) {
    rg_observe_arithmetic();
    return 0;
}
