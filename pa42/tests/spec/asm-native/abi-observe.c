#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

extern uint64_t rg_clobbered_call(uint64_t value, uint64_t preserved);

uint64_t rg_c_clobber(uint64_t value) {
    return value + UINT64_C(11);
}

void rg_observe_clobber(void) {
    printf("%" PRIu64 "\n", rg_clobbered_call(31, 41));
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_observe_clobber();
    return 0;
}
#endif
