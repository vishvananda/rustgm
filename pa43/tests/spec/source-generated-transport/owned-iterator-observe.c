#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

static uint32_t trace;

extern void inspect_owned_iterator(void);

void trace_record(uint8_t digit) {
    trace = trace * 10 + digit;
}

uint32_t trace_read(void) {
    return trace;
}

void report_owned_iterator(uint8_t id, uint32_t at_yield, uint32_t caller,
                           uint32_t exhaust, uint32_t repeat) {
    printf("%u %" PRIu32 " %" PRIu32 " %" PRIu32 " %" PRIu32 "\n",
           (unsigned)id, at_yield, caller, exhaust, repeat);
}

int main(void) {
    inspect_owned_iterator();
    return 0;
}
