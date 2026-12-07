#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static unsigned effects;
void rg_generator_effect(void) { ++effects; }
void rg_generator_observe(uint8_t value) {
    if (value != 73 || effects != 0) abort();
    printf("%u %u\n", (unsigned)value, effects);
}
