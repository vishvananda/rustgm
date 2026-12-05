#include <inttypes.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>

extern uint8_t rg_poll_byte(void);
extern uint32_t rg_poll_word(void);
extern bool rg_poll_flag(void);
extern double rg_poll_float(void);
extern unsigned __int128 rg_poll_wide(void);

void rg_observe_ready(void) {
    const unsigned __int128 wide = rg_poll_wide();
    printf("%u %" PRIu32 " %d %.2f %" PRIu64 " %" PRIu64 "\n",
           (unsigned)rg_poll_byte(), rg_poll_word(), rg_poll_flag(),
           rg_poll_float(), (uint64_t)(wide >> 64), (uint64_t)wide);
}

__attribute__((weak)) int main(void) {
    rg_observe_ready();
    return 0;
}
