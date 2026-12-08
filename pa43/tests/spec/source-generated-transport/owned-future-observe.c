#include <inttypes.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>

static uint32_t trace;
extern void inspect_future(bool early);

void record_drop(uint8_t digit) {
    trace = trace * 10 + digit;
}

uint32_t read_drop_trace(void) {
    return trace;
}

void report_future(uint8_t digit, uint32_t while_owned, uint32_t after) {
    printf("%u %" PRIu32 " %" PRIu32 "\n", (unsigned)digit, while_owned, after);
}

int main(void) {
    inspect_future(true);
    inspect_future(false);
    return 0;
}
