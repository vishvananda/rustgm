#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

extern int32_t rg_const_operands(int32_t value);
extern int32_t rg_read_static(void);
extern uintptr_t rg_symbol_address(void);

void rg_asm_target(void) {}

void rg_observe_operands(void) {
    printf("%" PRId32 " %" PRId32 " %d\n", rg_const_operands(37), rg_read_static(),
           rg_symbol_address() == (uintptr_t)rg_asm_target);
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_observe_operands();
    return 0;
}
#endif
