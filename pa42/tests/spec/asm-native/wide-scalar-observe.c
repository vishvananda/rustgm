#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

extern __uint128_t rg_swap_128(__uint128_t value);

void rg_observe_wide(void) {
    const __uint128_t input =
        ((__uint128_t)UINT64_C(0x0123456789abcdef) << 64) |
        UINT64_C(0xfedcba9876543210);
    const __uint128_t output = rg_swap_128(input);
    printf("%016" PRIx64 " %016" PRIx64 "\n", (uint64_t)(output >> 64), (uint64_t)output);
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_observe_wide();
    return 0;
}
#endif
