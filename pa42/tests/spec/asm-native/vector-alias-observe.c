#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

extern float rg_xmm_alias(float value);
extern float rg_ymm_alias(float value);
extern uint32_t rg_float_bits(float value);

void rg_observe_vector_aliases(void) {
    const uint32_t nan_bits = UINT32_C(0x7fc01234);
    float nan;
    memcpy(&nan, &nan_bits, sizeof nan);
    printf("%.2f %.2f %08" PRIx32 "\n",
           rg_xmm_alias(3.75f), rg_ymm_alias(-1.25f), rg_float_bits(nan));
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_observe_vector_aliases();
    return 0;
}
#endif
