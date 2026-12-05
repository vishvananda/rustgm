#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

extern uint16_t rg_word(uint16_t value);
extern uint16_t rg_fixed_word(uint16_t value);
extern uint32_t rg_low(uint32_t value);
extern uint64_t rg_high(uint64_t value);
extern uint16_t rg_default(uint16_t value);
extern float rg_sse_scalar(float value);

void rg_observe_registers(void) {
    printf("%u %u %08" PRIx32 " %016" PRIx64 " %u %.2f\n",
           (unsigned)rg_word(65534), (unsigned)rg_fixed_word(65532),
           rg_low(UINT32_C(0x1234fffe)), rg_high(UINT64_C(0x0123456789abfeff)),
           (unsigned)rg_default(0x7123), (double)rg_sse_scalar(1.75f));
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_observe_registers();
    return 0;
}
#endif
