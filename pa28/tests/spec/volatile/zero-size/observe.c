#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

void report_volatile_events(uint32_t events) {
    printf("%" PRIu32 "\n", events);
}
