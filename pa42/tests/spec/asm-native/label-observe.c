#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

extern uint64_t rg_asm_paths(uint64_t value);
extern uint64_t rg_asm_jump(uint64_t value);
extern uint64_t rg_asm_output(uint64_t value);

void rg_observe_labels(void) {
    printf("%" PRIu64 " %" PRIu64 " %" PRIu64 " %" PRIu64 " %" PRIu64
           " %" PRIu64 " %" PRIu64 "\n",
           rg_asm_paths(0), rg_asm_paths(1), rg_asm_paths(2),
           rg_asm_jump(0), rg_asm_jump(3), rg_asm_output(0), rg_asm_output(1));
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_observe_labels();
    return 0;
}
#endif
