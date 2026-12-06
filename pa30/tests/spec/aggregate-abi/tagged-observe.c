#include <inttypes.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

typedef struct FloatValue {
    uint32_t tag;
    union { double real; } payload;
} FloatValue;

typedef struct MixedValue {
    uint32_t tag;
    union { double real; uint64_t integer; } payload;
} MixedValue;

typedef struct SmallValue {
    uint8_t tag;
    union { float real; } payload;
} SmallValue;

_Static_assert(sizeof(FloatValue) == 16 && offsetof(FloatValue, payload) == 8, "float layout");
_Static_assert(sizeof(MixedValue) == 16 && offsetof(MixedValue, payload) == 8, "mixed layout");
_Static_assert(sizeof(SmallValue) == 8 && offsetof(SmallValue, payload) == 4, "small layout");

extern FloatValue rust_float(FloatValue);
extern MixedValue rust_mixed_value(MixedValue);
extern SmallValue rust_small(SmallValue);

FloatValue host_float(FloatValue value) {
    value.payload.real += 3.0;
    return value;
}

MixedValue host_mixed(MixedValue value) {
    value.payload.integer += 5;
    return value;
}

SmallValue host_small(SmallValue value) {
    value.payload.real += 2.0f;
    return value;
}

void print_imports(double floating, uint64_t mixed, float small) {
    printf("%.2f %" PRIu64 " %.2f\n", floating, mixed, (double)small);
}

void check_exports(void) {
    const FloatValue from_empty = rust_float((FloatValue){.tag = 0});
    const FloatValue from_real = rust_float((FloatValue){.tag = 1, .payload.real = 4.0});
    const MixedValue from_mixed = rust_mixed_value((MixedValue){.tag = 1, .payload.integer = 91});
    const MixedValue from_mixed_real = rust_mixed_value((MixedValue){.tag = 0, .payload.real = -2.5});
    const SmallValue small = rust_small((SmallValue){.tag = 1, .payload.real = -4.0f});
    printf("%" PRIu32 " %.2f %" PRIu32 " %.2f %" PRIu32 " %" PRIu64 " %" PRIu32 " %.2f %u %.2f\n",
           from_empty.tag, from_empty.payload.real, from_real.tag, from_real.payload.real,
           from_mixed.tag, from_mixed.payload.integer, from_mixed_real.tag, from_mixed_real.payload.real,
           (unsigned)small.tag, (double)small.payload.real);
}
