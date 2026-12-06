#include <stdbool.h>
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

static bool arm;
void rg_generator_set_arm(bool value) { arm = value; }
bool rg_generator_arm(void) { return arm; }
bool rg_generator_loop(uint8_t value) { return value < 15; }
bool rg_generator_emit(uint8_t value) { return value >= 7; }
