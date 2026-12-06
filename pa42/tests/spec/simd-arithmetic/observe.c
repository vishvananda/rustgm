#include <inttypes.h>
#include <limits.h>
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef float Floats __attribute__((vector_size(16)));
typedef int32_t Words __attribute__((vector_size(16)));
typedef double Doubles __attribute__((vector_size(16)));
typedef int64_t DoubleWords __attribute__((vector_size(16)));
typedef int8_t ByteFlags __attribute__((vector_size(16)));
typedef union { Floats vector; uint64_t integer; } VectorUnion;

_Static_assert(sizeof(VectorUnion) == 16 && _Alignof(VectorUnion) == 16, "vector union layout");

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
extern Floats rg_float_shuffle(Floats, Floats);
extern Doubles rg_double_shuffle(Doubles, Doubles);
extern Floats rg_const_shuffle(void);
extern VectorUnion rg_rotate_vector_union(VectorUnion);
extern Doubles rg_replace_low(Doubles, Doubles);
extern int32_t rg_fixed_lane(Words);
extern Words rg_replace_word(Words, uint32_t, int32_t);
extern int32_t rg_get_word(Words, uint32_t);
extern int32_t rg_const_lane(void);
extern Floats rg_select_floats(Words, Floats, Floats);
extern Floats rg_select_with_byte_mask(const uint8_t *, Floats, Floats);
extern Words rg_select_max(Words, Words);
extern Words rg_select_min(Words, Words);
extern Words rg_const_select(void);
extern Words rg_const_min(void);
extern Floats rg_select_packed_floats(int8_t, Floats, Floats);
extern void rg_select_packed_array(int32_t *, const uint8_t *, const int32_t *, const int32_t *);
extern Words rg_const_select_packed(void);
extern Words rg_const_select_packed_array(void);
extern Floats rg_xor_floats(Floats, Floats);
extern Words rg_const_xor(void);
extern Words rg_negate_words(Words);
extern Words rg_const_negate_words(void);
extern Floats rg_negate_floats(Floats);
extern Doubles rg_const_negate_doubles(void);
extern Floats rg_splat_float(float);
extern Doubles rg_splat_double(double);
extern Floats rg_abs_floats(Floats);
extern Doubles rg_abs_doubles(Doubles);
extern Floats rg_const_splat(void);
extern Doubles rg_const_abs(void);
extern Words rg_fold_bits(Words);
extern int32_t rg_fold_integer_sum(Words, int32_t);
extern int32_t rg_fold_integer_product(Words, int32_t);
extern float rg_fold_float_sum(Floats, float);
extern double rg_fold_double_product(Doubles, double);
extern Words rg_const_fold_bits(void);
extern float rg_const_fold_float(void);
extern double rg_const_fold_double(void);
extern Words rg_narrow_and_sign_extend(Words);
extern Floats rg_integers_to_float(Words);
extern Words rg_float_to_integers(Floats);
extern Words rg_float_to_unsigned_bits(Floats);
extern Words rg_saturating_float_cast(Floats);
extern Words rg_const_unsigned_cast(void);
extern Words rg_const_saturating_cast(void);
extern Words rg_extrema(Words);
extern Words rg_const_extrema(void);
extern Words rg_unordered_reductions(Words);
extern float rg_unordered_float_sum(Floats);
extern double rg_unordered_double_product(Doubles);
extern Words rg_saturating_add(Words, Words);
extern Words rg_saturating_sub(Words, Words);
extern Words rg_saturating_unsigned_add(Words, Words);
extern Words rg_saturating_unsigned_sub(Words, Words);
extern Words rg_const_saturating_sub(void);
extern Words rg_const_saturating_unsigned_add(void);
extern bool rg_reduce_bytes(ByteFlags, ByteFlags);
extern bool rg_reduce_words(Words, Words);
extern bool rg_const_mask_checks(void);
extern uint16_t rg_pack_mask(const int32_t *);
extern uint32_t rg_pack_constant_mask(uint8_t (*)[2]);

VectorUnion host_rotate_vector_union(VectorUnion value) {
    Floats lanes = value.vector;
    return (VectorUnion){.vector = {lanes[3], lanes[2], lanes[1], lanes[0]}};
}

static void floats(Floats lanes) {
    printf("%.2f %.2f %.2f %.2f\n", (double)lanes[0], (double)lanes[1],
           (double)lanes[2], (double)lanes[3]);
}

static void words(Words lanes) {
    printf("%" PRId32 " %" PRId32 " %" PRId32 " %" PRId32 "\n",
           lanes[0], lanes[1], lanes[2], lanes[3]);
}

static void float_bits(Floats lanes) {
    uint32_t bits[4];
    memcpy(bits, &lanes, sizeof bits);
    printf("%08" PRIx32 " %08" PRIx32 " %08" PRIx32 " %08" PRIx32 "\n",
           bits[0], bits[1], bits[2], bits[3]);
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

static void shuffles(void) {
    const uint32_t left[4] = {0x3f800000, 0x40a00000, 0x7fc12345, 0x80000000};
    const uint32_t right[4] = {0x40000000, 0x40400000, 0x7f800000, 0x00000001};
    Floats a, b, shuffled;
    memcpy(&a, left, sizeof a);
    memcpy(&b, right, sizeof b);
    shuffled = rg_float_shuffle(a, b);
    float_bits(shuffled);

    const uint64_t double_left[2] = {UINT64_C(0x8000000000000000), 0};
    const uint64_t double_right[2] = {0, UINT64_C(0x7ff8000000000123)};
    Doubles x, y, mixed;
    memcpy(&x, double_left, sizeof x);
    memcpy(&y, double_right, sizeof y);
    mixed = rg_double_shuffle(x, y);
    uint64_t double_bits[2];
    memcpy(double_bits, &mixed, sizeof double_bits);
    printf("%016" PRIx64 " %016" PRIx64 "\n", double_bits[0], double_bits[1]);
    floats(rg_const_shuffle());
}

static void indexed_lanes(void) {
    const uint64_t left[2] = {0, UINT64_C(0x8000000000000000)};
    const uint64_t right[2] = {UINT64_C(0x7ff800000000abc9), UINT64_MAX};
    Doubles a, b;
    memcpy(&a, left, sizeof a);
    memcpy(&b, right, sizeof b);
    Doubles replaced = rg_replace_low(a, b);
    uint64_t bits[2];
    memcpy(bits, &replaced, sizeof bits);
    printf("%016" PRIx64 " %016" PRIx64 "\n", bits[0], bits[1]);
    const Words words_in = {10, -20, 30, 40};
    Words observed;
    for (uint32_t index = 0; index < 4; ++index) {
        Words updated = rg_replace_word(words_in, index, (int32_t)index - 100);
        Words expected = words_in;
        expected[index] = (int32_t)index - 100;
        observed[index] = memcmp(&updated, &expected, sizeof updated) == 0
                            ? rg_get_word(updated, index) : INT32_MAX;
    }
    words(observed);
    printf("%" PRId32 " %" PRId32 "\n", rg_fixed_lane(words_in), rg_const_lane());
}

static void selected_lanes(void) {
    const uint32_t first[4] = {0x7fc0abcd, 0x3f800000, 0x80000000, 0x40000000};
    const uint32_t second[4] = {0, 0x7fc01234, 1, 0xff800000};
    const _Alignas(4) uint8_t bytes[4] = {0, UINT8_MAX, 0, UINT8_MAX};
    Floats yes, no;
    memcpy(&yes, first, sizeof yes);
    memcpy(&no, second, sizeof no);
    float_bits(rg_select_floats((Words){-1, 0, -1, 0}, yes, no));
    float_bits(rg_select_with_byte_mask(bytes, yes, no));
    const Words a = {INT32_MIN, -1, 4, 0};
    const Words b = {0, -2, 3, 0};
    words(rg_select_max(a, b));
    words(rg_select_min(a, b));
    words(rg_const_select());
    words(rg_const_min());
    float_bits(rg_select_packed_floats(-11, yes, no));
    words(rg_const_select_packed());
    words(rg_const_select_packed_array());
    const uint8_t packed[2] = {0xa5, 0xf2};
    _Alignas(64) const int32_t left[16] = {0, 1, 2, 3, 4, 5, 6, 7, 8, 9};
    _Alignas(64) const int32_t right[16] = {100, 101, 102, 103, 104, 105, 106, 107, 108, 109};
    _Alignas(64) int32_t out[16];
    rg_select_packed_array(out, packed, left, right);
    for (unsigned i = 0; i < 10; ++i)
        printf("%s%" PRId32, i == 0 ? "" : " ", out[i]);
    puts("");
}

static void bitwise_lanes(void) {
    const uint32_t left[4] = {0x7fc0abcd, 0x80000000, 0, 0xff800000};
    const uint32_t right[4] = {0x80000000, 0, 1, 0x80000000};
    Floats a, b;
    memcpy(&a, left, sizeof a);
    memcpy(&b, right, sizeof b);
    float_bits(rg_xor_floats(a, b));
    words(rg_const_xor());

    const ByteFlags bytes_full = {-1, -1, -1, -1, -1, -1, -1, -1,
                                 -1, -1, -1, -1, -1, -1, -1, -1};
    const ByteFlags bytes_mixed = {0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, -1};
    const Words words_full = {-1, -1, -1, -1};
    const Words words_mixed = {0, 0, 0, -1};
    printf("%d %d %d\n", rg_reduce_bytes(bytes_mixed, bytes_full),
           rg_reduce_bytes((ByteFlags){0}, bytes_full), rg_reduce_bytes(bytes_mixed, bytes_mixed));
    printf("%d %d %d %d\n", rg_reduce_words(words_mixed, words_full),
           rg_reduce_words((Words){0}, words_full), rg_reduce_words(words_mixed, words_mixed),
           rg_const_mask_checks());
    const _Alignas(64) int32_t mask[16] = {-1, 0, -1, 0, 0, 0, 0, -1, -1, 0};
    uint8_t packed[2];
    const uint32_t widened = rg_pack_constant_mask(&packed);
    printf("%" PRIu16 " %" PRIu32 " %u %u\n", rg_pack_mask(mask), widened,
           (unsigned)packed[0], (unsigned)packed[1]);
}

static void negated_lanes(void) {
    words(rg_negate_words((Words){INT32_MIN, 5, -4, 0}));
    words(rg_const_negate_words());
    const uint32_t input[4] = {0x7fc0abcd, 0x80000000, 1, 0xff800000};
    Floats floats_in;
    memcpy(&floats_in, input, sizeof floats_in);
    float_bits(rg_negate_floats(floats_in));
}

static void double_bits(Doubles doubles) {
    uint64_t bits[2];
    memcpy(bits, &doubles, sizeof bits);
    printf("%016" PRIx64 " %016" PRIx64 "\n", bits[0], bits[1]);
}

static void floating_unary_lanes(void) {
    const uint32_t bits[4] = {0xffc0abcd, 0x80000000, 0x80000001, 0xff800000};
    Floats input;
    float negative_nan;
    memcpy(&input, bits, sizeof input);
    memcpy(&negative_nan, bits, sizeof negative_nan);
    float_bits(rg_splat_float(negative_nan));
    double_bits(rg_splat_double(-0.0));
    float_bits(rg_abs_floats(input));
    const uint64_t double_input[2] = {UINT64_C(0xfff800000000abcd), UINT64_C(0x8000000000000001)};
    Doubles doubles;
    memcpy(&doubles, double_input, sizeof doubles);
    double_bits(rg_abs_doubles(doubles));
    float_bits(rg_const_splat());
    double_bits(rg_const_abs());
}

static void reduced_lanes(void) {
    words(rg_fold_bits((Words){15, 14, 10, 6}));
    printf("%" PRId32 " %" PRId32 "\n",
           rg_fold_integer_sum((Words){INT32_MAX, 1, 5, -2}, 7),
           rg_fold_integer_product((Words){INT32_MAX, 2, 3, 1}, 5));
    printf("%.2f %.2f\n", (double)rg_fold_float_sum((Floats){1e20f, 1, -1e20f, 3}, 2),
           rg_fold_double_product((Doubles){0.5, 4}, 2));
    words(rg_const_fold_bits());
    printf("%.2f %.2f\n", (double)rg_const_fold_float(), rg_const_fold_double());
}

static void converted_lanes(void) {
    words(rg_narrow_and_sign_extend((Words){-32768, 65537, 32767, 65535}));
    floats(rg_integers_to_float((Words){-1, 0, 123456, -123}));
    words(rg_float_to_integers((Floats){5.75f, -6.75f, 2147483520.0f, -2147483648.0f}));
    words(rg_float_to_unsigned_bits((Floats){-0.5f, 5.75f, 4294967040.0f, 0.0f}));
    words(rg_saturating_float_cast((Floats){__builtin_nanf(""), __builtin_inff(), -__builtin_inff(), 3.75f}));
    words(rg_const_unsigned_cast());
    words(rg_const_saturating_cast());
}

static void extrema_and_unordered_lanes(void) {
    words(rg_extrema((Words){-1, 1, -2, 4}));
    words(rg_const_extrema());
    words(rg_unordered_reductions((Words){INT32_MAX, 2, 3, 1}));
    printf("%.2f %.2f\n", (double)rg_unordered_float_sum((Floats){1, 2, 3, 4}),
           rg_unordered_double_product((Doubles){0.5, 4}));
}

static void saturating_lanes(void) {
    const Words signed_input = {INT32_MAX, INT32_MIN, 5, -5};
    const Words unsigned_input = {-1, 0, 3, 8};
    const Words unsigned_change = {1, 4, 5, 6};
    words(rg_saturating_add(signed_input, (Words){1, -1, -3, 3}));
    words(rg_saturating_sub(signed_input, (Words){-1, 1, -3, 3}));
    words(rg_saturating_unsigned_add(unsigned_input, unsigned_change));
    words(rg_saturating_unsigned_sub(unsigned_input, unsigned_change));
    words(rg_const_saturating_sub());
    words(rg_const_saturating_unsigned_add());
}

extern Words rg_masked_memory(int32_t *, int32_t *);
extern Words rg_const_masked_memory(void);

static void masked_memory_lanes(void) {
    int32_t a = 11;
    int32_t b = 19;
    words(rg_masked_memory(&a, &b));
    printf("%" PRId32 " %" PRId32 "\n", a, b);
    words(rg_const_masked_memory());
}

extern Words rg_shift_left(Words, Words);
extern Words rg_shift_signed_right(Words, Words);
extern Words rg_shift_unsigned_right(Words, Words);
extern Words rg_const_shifted_words(void);

static void shifted_lanes(void) {
    const Words values = {-8, -1, 8, INT32_MIN};
    const Words counts = {1, 31, 3, 31};
    words(rg_shift_left((Words){1, INT32_MAX, 1, 1}, (Words){1, 1, 3, 31}));
    words(rg_shift_signed_right(values, counts));
    words(rg_shift_unsigned_right(values, counts));
    words(rg_const_shifted_words());
}

extern Words rg_divided_words(Words, Words);
extern Words rg_word_remainders(Words, Words);
extern Words rg_unsigned_division(Words, Words);
extern Words rg_unsigned_remainders(Words, Words);
extern Floats rg_divided_floats(Floats, Floats);
extern Floats rg_float_remainders(Floats, Floats);
extern Words rg_const_word_remainders(void);

static void divided_lanes(void) {
    const Words signed_numerators = {-7, 7, -7, INT32_MIN};
    const Words signed_denominators = {3, -3, -3, 2};
    const Words unsigned_numerators = {-1, INT32_MIN, 9, 24};
    const Words unsigned_denominators = {3, 3, 4, 2};
    const Floats numerators = {3.0f, -7.0f, 8.0f, -0.0f};
    const Floats denominators = {2.0f, 2.0f, 4.0f, 2.0f};
    words(rg_divided_words(signed_numerators, signed_denominators));
    words(rg_word_remainders(signed_numerators, signed_denominators));
    words(rg_unsigned_division(unsigned_numerators, unsigned_denominators));
    words(rg_unsigned_remainders(unsigned_numerators, unsigned_denominators));
    floats(rg_divided_floats(numerators, denominators));
    floats(rg_float_remainders(numerators, denominators));
    words(rg_const_word_remainders());
}

extern void rg_lane_bits(Words (*)[5], Words);
extern Words rg_const_rearranged_bits(void);
extern Words rg_const_counted_bits(void);

static void counted_lanes(void) {
    Words output[5];
    rg_lane_bits(&output, (Words){0, INT32_MIN, 0x01020304, -1});
    for (size_t lane = 0; lane < sizeof(output) / sizeof(output[0]); ++lane) {
        words(output[lane]);
    }
    words(rg_const_rearranged_bits());
    words(rg_const_counted_bits());
}

extern Words rg_funnel_left(Words, Words, Words);
extern Words rg_funnel_right(Words, Words, Words);
extern Words rg_const_funnel_shifted(void);

static void funnel_lanes(void) {
    const Words high = {0x13579bdf, 0x13579bdf, 0x13579bdf, INT32_MIN};
    const int32_t lower_word = (int32_t)UINT32_C(0xfedcba98);
    const Words low = {lower_word, lower_word, lower_word, 1};
    const Words counts = {0, 8, 31, 1};
    words(rg_funnel_left(high, low, counts));
    words(rg_funnel_right(high, low, counts));
    words(rg_const_funnel_shifted());
}

extern void rg_round_lanes(Floats (*)[5], Floats);
extern void rg_float_math_lanes(Floats (*)[8], Floats, Floats);
extern Floats rg_fused_lanes(Floats, Floats, Floats);
extern Floats rg_const_round_lanes(void);

static void floating_math_lanes(void) {
    Floats rounded[5];
    rg_round_lanes(&rounded, (Floats){2.5f, -2.5f, 0.5f, -0.5f});
    for (size_t i = 0; i < sizeof(rounded) / sizeof(rounded[0]); ++i) {
        floats(rounded[i]);
    }
    Floats math[8];
    rg_float_math_lanes(&math, (Floats){0.0f, -0.0f, 0.0f, -0.0f}, (Floats){1, 2, 4, 16});
    for (size_t i = 0; i < sizeof(math) / sizeof(math[0]); ++i) {
        floats(math[i]);
    }
    float_bits(rg_fused_lanes((Floats){0x1.000002p0f, 1.0f, 2.0f, 3.0f},
                              (Floats){0x1.fffffcp-1f, 2.0f, 3.0f, 4.0f},
                              (Floats){-1.0f, 1.0f, 1.0f, 1.0f}));
    floats(rg_const_round_lanes());
}

extern Floats rg_minimum_number(Floats, Floats);
extern Floats rg_maximum_number(Floats, Floats);
extern Words rg_carryless_words(Words, Words);
extern Doubles rg_const_numeric_extrema(void);

static void numeric_extrema_lanes(void) {
    Floats left = {0.0f, -7.0f, 2.0f, -0.0f};
    Floats right = {5.0f, 0.0f, -3.0f, 0.0f};
    const uint32_t signaling = UINT32_C(0x7f800123);
    const uint32_t quiet = UINT32_C(0x7fc00123);
    memcpy((char *)&left, &signaling, sizeof(signaling));
    memcpy((char *)&right + sizeof(float), &quiet, sizeof(quiet));
    Floats minimum = rg_minimum_number(left, right);
    Floats maximum = rg_maximum_number(left, right);
    if (minimum[3] == 0.0f) {
        minimum[3] = 0.0f;
    }
    if (maximum[3] == 0.0f) {
        maximum[3] = 0.0f;
    }
    floats(minimum);
    floats(maximum);
    Floats both_nan = rg_minimum_number(left, left);
    printf("%d\n", __builtin_isnan(both_nan[0]));
    double_bits(rg_const_numeric_extrema());
    words(rg_carryless_words((Words){-1, 0, 3, 8}, (Words){3, -1, 7, INT32_MIN}));
}

extern Words rg_offset_addresses(const int32_t *);
extern Words rg_const_offset_addresses(void);

static void address_lanes(void) {
    const int32_t values[] = {13, 23, 29, 31};
    words(rg_offset_addresses(&values[1]));
    words(rg_const_offset_addresses());
}

extern Words rg_contiguous_memory(int32_t *);
extern Words rg_const_contiguous_memory(void);

static void contiguous_memory_lanes(void) {
    _Alignas(16) int32_t values[] = {11, 13, 19, 23};
    words(rg_contiguous_memory(values));
    printf("%" PRId32 " %" PRId32 " %" PRId32 " %" PRId32 "\n",
           values[0], values[1], values[2], values[3]);
    words(rg_const_contiguous_memory());
}

extern void rg_long_lanes(uint32_t *, const uint32_t *, const uint32_t *);
extern void rg_long_bits(uint32_t *, const uint32_t *, int32_t);
extern void rg_long_select(uint32_t *, uint32_t *, uint8_t *, const uint32_t *, const uint32_t *);
extern void rg_long_sqrt(float *, const float *);
extern void rg_long_funnel(uint32_t *, const uint32_t *, const uint32_t *, const uint32_t *);
extern void rg_long_reduce(int32_t *, const int32_t *);
extern void rg_long_cast(int16_t *, int32_t *, const int32_t *, const float *);
extern void rg_long_memory(int32_t *, int32_t *, int32_t *, int32_t *const *,
                           const intptr_t *, const int32_t *, const int32_t *);

static void long_lanes(void) {
    _Alignas(1024) uint32_t a[256], b[256], output[256];
    unsigned matches = 0;
    for (uint32_t i = 0; i < 256; ++i) {
        a[i] = UINT32_MAX - i;
        b[i] = 3 * i + 2;
    }
    rg_long_lanes(output, a, b);
    for (uint32_t i = 0; i < 256; ++i) {
        matches += output[i] == 2 * i + 1;
    }
    printf("%" PRIu32 " %" PRIu32 " %" PRIu32 " %u\n",
           output[0], output[128], output[255], matches);
    rg_long_bits(output, a, INT32_C(0x15f));
    matches = 0;
    for (uint32_t i = 0; i < 256; ++i) {
        matches += output[i] == ((UINT32_C(0) - a[i]) ^ UINT32_C(0x15f));
    }
    printf("%" PRIu32 " %" PRIu32 " %" PRIu32 " %u\n",
           output[0], output[128], output[255], matches);
}

static void long_masks(void) {
    _Alignas(1024) uint32_t a[256] = {0}, b[256] = {0};
    _Alignas(1024) uint32_t chosen[256], chosen_packed[256];
    uint8_t packed[32];
    unsigned matches = 0;
    for (uint32_t i = 0; i < 256; ++i) {
        const bool first = i % 3 != 1;
        a[i] = first ? i : i + 31;
        b[i] = first ? i + 31 : i;
    }
    rg_long_select(chosen, chosen_packed, packed, a, b);
    for (uint32_t i = 0; i < 256; ++i) {
        const bool bit = ((packed[i / 8] >> (i % 8)) & 1) != 0;
        matches += bit == (a[i] < b[i]) && chosen[i] == i && chosen_packed[i] == i;
    }
    printf("%u %u %u\n", (unsigned)packed[0], (unsigned)packed[31], matches);
}

static void long_arithmetic(void) {
    _Alignas(1024) uint32_t high[256], low[256], shift[256], words[256];
    _Alignas(1024) float square[256], roots[256];
    unsigned counts_match = 0, roots_match = 0;
    for (uint32_t i = 0; i < 256; ++i) {
        high[i] = i + 1;
        low[i] = UINT32_C(0x80000000) | i;
        shift[i] = i % 32;
        square[i] = (float)(i * i);
    }
    rg_long_funnel(words, high, low, shift);
    rg_long_sqrt(roots, square);
    for (uint32_t i = 0; i < 256; ++i) {
        const uint32_t s = shift[i];
        const uint32_t expected = s == 0 ? high[i] : (high[i] << s) | (low[i] >> (32 - s));
        counts_match += words[i] == expected;
        roots_match += roots[i] == (float)i;
    }
    printf("%" PRIu32 " %" PRIu32 " %" PRIu32 " %u\n",
           words[0], words[1], words[31], counts_match);
    printf("%.0f %.0f %.0f %u\n", roots[0], roots[128], roots[255], roots_match);
}

static void long_reductions(void) {
    _Alignas(1024) int32_t input[256];
    int32_t output[6];
    for (int32_t i = 0; i < 256; ++i) {
        input[i] = i;
    }
    rg_long_reduce(output, input);
    printf("%" PRId32 " %" PRId32 " %" PRId32 " %" PRId32 " %" PRId32 " %" PRId32 "\n",
           output[0], output[1], output[2], output[3], output[4], output[5]);
}

static void long_casts(void) {
    static const float samples[] = {NAN, INFINITY, -INFINITY, -12.75f, 1.0e20f, -1.0e20f, 84.5f};
    static const int32_t expected[] = {0, INT32_MAX, INT32_MIN, -12, INT32_MAX, INT32_MIN, 84};
    _Alignas(1024) int32_t integers[256], saturated[256];
    _Alignas(1024) float floats_in[256];
    _Alignas(512) int16_t narrow[256];
    unsigned narrow_ok = 0, saturated_ok = 0;
    for (int32_t i = 0; i < 256; ++i) {
        integers[i] = i * 65535 - 100000;
        floats_in[i] = samples[i % 7];
    }
    rg_long_cast(narrow, saturated, integers, floats_in);
    for (unsigned i = 0; i < 256; ++i) {
        narrow_ok += (uint16_t)narrow[i] == (uint16_t)integers[i];
        saturated_ok += saturated[i] == expected[i % 7];
    }
    printf("%" PRId32 " %" PRId32 " %" PRId32 " %" PRId32 " %u %u\n",
           saturated[0], saturated[1], saturated[2], saturated[3], narrow_ok, saturated_ok);
}

static void long_memory(void) {
    const int32_t original[] = {11, 17, 23};
    int32_t lanes[] = {11, 17, 23};
    int32_t scattered[] = {11, 17, 23};
    _Alignas(2048) int32_t *pointers[256];
    _Alignas(2048) intptr_t offsets[256];
    _Alignas(1024) int32_t masks[256], values[256], contiguous[256];
    _Alignas(1024) int32_t gathered[256], loaded[256];
    unsigned gather_ok = 0, scatter_ok = 0, load_ok = 0, store_ok = 0;
    for (int32_t i = 0; i < 256; ++i) {
        masks[i] = i % 5 == 0 ? -1 : 0;
        pointers[i] = masks[i] ? &lanes[1] : NULL;
        offsets[i] = i % 3 - 1;
        values[i] = 1000 + i;
        contiguous[i] = 4000 + i;
        if (masks[i]) scattered[i % 3] = values[i];
    }
    rg_long_memory(gathered, loaded, contiguous, pointers, offsets, values, masks);
    for (int32_t i = 0; i < 256; ++i) {
        gather_ok += gathered[i] == (masks[i] ? original[i % 3] : values[i]);
        load_ok += loaded[i] == (masks[i] ? 4000 + i : values[i]);
        store_ok += contiguous[i] == (masks[i] ? values[i] : 4000 + i);
    }
    for (unsigned i = 0; i < 3; ++i) scatter_ok += lanes[i] == scattered[i];
    printf("%u %u %u %u\n", gather_ok, scatter_ok, load_ok, store_ok);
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
    shuffles();
    floats(rg_rotate_vector_union((VectorUnion){.vector = {1.0f, 2.0f, 3.0f, 4.0f}}).vector);
    indexed_lanes();
    selected_lanes();
    bitwise_lanes();
    negated_lanes();
    double_bits(rg_const_negate_doubles());
    floating_unary_lanes();
    reduced_lanes();
    converted_lanes();
    extrema_and_unordered_lanes();
    saturating_lanes();
    masked_memory_lanes();
    shifted_lanes();
    divided_lanes();
    counted_lanes();
    funnel_lanes();
    floating_math_lanes();
    numeric_extrema_lanes();
    address_lanes();
    contiguous_memory_lanes();
    long_lanes();
    long_masks();
    long_arithmetic();
    long_reductions();
    long_casts();
    long_memory();
}

/* The Rust oracle uses the same observer through a C entry point. */
__attribute__((weak)) int main(void) {
    rg_observe_arithmetic();
    return 0;
}
