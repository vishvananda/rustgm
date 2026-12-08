#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

void record(uint32_t tag, uint8_t byte, uint64_t word, double real) {
    printf("%" PRIu32 " %u %" PRIu64 " %.2f\n", tag, (unsigned)byte, word, real);
}
