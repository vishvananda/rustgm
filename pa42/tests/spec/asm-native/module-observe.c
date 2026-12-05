#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

#ifndef NAKED_ONLY
extern uint64_t rg_global_asm(uint64_t value);
extern uint64_t rg_global_tail(uint64_t value);
extern uint64_t rg_global_load(void);
#endif
extern uint64_t rg_naked(uint64_t value);
extern uint64_t rg_naked_tail(uint64_t value);
extern uint64_t rg_naked_wrapped(uint64_t value);

void rg_observe_module_assembly(void) {
#ifndef NAKED_ONLY
    printf("%" PRIu64 " %" PRIu64 " %" PRIu64 " ",
           rg_global_asm(1), rg_global_tail(2), rg_global_load());
#endif
    printf("%" PRIu64 " %" PRIu64 " %" PRIu64 "\n",
           rg_naked(11), rg_naked_tail(2), rg_naked_wrapped(20));
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_observe_module_assembly();
    return 0;
}
#endif
