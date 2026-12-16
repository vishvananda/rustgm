#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

__extension__ typedef _Float16 Half;
__extension__ typedef __float128 Quad;

extern Half rg_half_roundtrip(Half);
extern Quad rg_quad_roundtrip(Quad, Quad (*)(Quad));

// Inspect both calls before returning their arguments. Matching round-trip
// bytes alone would also accept code that skipped either identity call.
static unsigned half_calls;
static unsigned quad_calls;

Half rg_half_identity(Half value) {
    const uint16_t expected[] = { UINT16_C(0x8000), UINT16_C(0xfe35) };
    uint16_t bits;
    memcpy(&bits, &value, sizeof bits);
    if (half_calls >= 2 || bits != expected[half_calls]) {
        abort();
    }
    ++half_calls;
    return value;
}

static Quad quad_identity(Quad value) {
    uint64_t words[2];
    memcpy(words, &value, sizeof words);
    if (words[0] != UINT64_C(0x7fff8123456789ab) ||
        words[1] != UINT64_C(0x0123456789abcdef)) {
        abort();
    }
    ++quad_calls;
    return value;
}

void rg_observe_scalar_float(void) {
    uint16_t values[] = { UINT16_C(0x0000), UINT16_C(0x7e35) };
    for (unsigned i = 0; i < sizeof values / sizeof values[0]; ++i) {
        Half half;
        memcpy(&half, &values[i], sizeof half);
        half = rg_half_roundtrip(half);
        memcpy(&values[i], &half, sizeof half);
    }
    uint64_t words[] = { UINT64_C(0x0123456789abcdef), UINT64_C(0x7fff8123456789ab) };
    Quad quad;
    memcpy(&quad, words, sizeof quad);
    quad = rg_quad_roundtrip(quad, quad_identity);
    if (half_calls != 2 || quad_calls != 1) {
        abort();
    }
    memcpy(words, &quad, sizeof quad);
    printf("%04" PRIx16 " %04" PRIx16 " %016" PRIx64 " %016" PRIx64 "\n",
           values[0], values[1], words[0], words[1]);
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_observe_scalar_float();
    return 0;
}
#endif
