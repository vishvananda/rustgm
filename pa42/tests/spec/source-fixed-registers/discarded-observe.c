#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

extern uint32_t rg_discarded_fixed(uint32_t value);
extern uint8_t *rg_discarded_pointer(uint8_t *value);

void rg_discarded_observe(void) {
    uint8_t byte = 77;
    uint32_t value = rg_discarded_fixed(UINT32_C(0xfedcba98));
    int same = rg_discarded_pointer(&byte) == &byte;
    printf("%08" PRIx32 " %d %d\n", value, same, byte == 77);
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_discarded_observe();
    return 0;
}
#endif
