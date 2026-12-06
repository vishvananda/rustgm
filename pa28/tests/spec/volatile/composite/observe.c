#include <stdint.h>
#include <stdio.h>

void report(uint32_t a, uint32_t b, uint32_t c, uint32_t d, size_t length, uint8_t last) {
    printf("%u %u %u %u %zu %u\n", a, b, c, d, length, (unsigned)last);
}
