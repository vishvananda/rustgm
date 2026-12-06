#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

extern uint32_t rg_special_clobbers(double *, uint32_t);

void rg_observe_clobbers(void) {
    double values[] = { -13.0, -17.0, 23.0 };
    uint32_t result = rg_special_clobbers(&values[1], UINT32_C(84));
    printf("%" PRIu32 " %.0f %.0f %.0f\n", result, values[0], values[1], values[2]);
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_observe_clobbers();
    return 0;
}
#endif
