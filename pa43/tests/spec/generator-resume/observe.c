#include <stdint.h>
#include <stdio.h>

static unsigned effects;
void rg_generator_effect(void) { ++effects; }
void rg_generator_observe(uint8_t value) {
    printf("%u %u\n", (unsigned)value, effects);
}

uint8_t rg_generator_advance(uint8_t value) {
    ++effects;
    return (uint8_t)(value + 4);
}
