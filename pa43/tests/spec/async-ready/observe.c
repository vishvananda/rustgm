#include <inttypes.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>

extern uint8_t rg_poll_byte(void);
extern uint32_t rg_poll_word(uint64_t);
extern void rg_drop_word(uint64_t);
extern bool rg_poll_flag(void);
extern double rg_poll_float(float, double);
extern unsigned __int128 rg_poll_wide(void);
extern void rg_drop_suspending_future(uint8_t, uint8_t);
extern void rg_resume_suspending_future(uint8_t);
extern void rg_cancel_suspending_future(uint8_t);
extern void rg_resume_with_saved_local(uint8_t, uint8_t);
extern void rg_poll_two_awaits(uint8_t, uint8_t);

void rg_record_dormant_event(uint8_t event) {
    printf("dormant %" PRIu8 "\n", event);
}

void rg_record_suspend_event(uint8_t event) {
    printf("suspend %" PRIu8 "\n", event);
}

void rg_observe_ready(void) {
    const unsigned __int128 wide = rg_poll_wide();
    printf("%u %" PRIu32 " %d %.2f %" PRIu64 " %" PRIu64 "\n",
           (unsigned)rg_poll_byte(), rg_poll_word(UINT64_C(8294967315)), rg_poll_flag(),
           rg_poll_float(1.25f, 1.25), (uint64_t)(wide >> 64), (uint64_t)wide);
    rg_drop_word(UINT64_MAX);
    printf("%" PRIu32 " %.2f\n",
           rg_poll_word(UINT64_C(4294967305)), rg_poll_float(-0.5f, 3.75));
    rg_drop_suspending_future(UINT8_C(7), UINT8_C(47));
    rg_resume_suspending_future(UINT8_C(47));
    rg_cancel_suspending_future(UINT8_C(83));
    rg_resume_with_saved_local(UINT8_C(83), UINT8_C(47));
    rg_poll_two_awaits(UINT8_C(83), UINT8_C(47));
}

__attribute__((weak)) int main(void) {
    rg_observe_ready();
    return 0;
}
