#include <inttypes.h>
#include <stdio.h>

extern void inspect_coroutine(void);

void report_coroutine(uint8_t first, uint8_t second, uint8_t third, uint32_t returned) {
    printf("%u %u %u %" PRIu32 "\n", (unsigned)first, (unsigned)second, (unsigned)third, returned);
}

int main(void) {
    inspect_coroutine();
    return 0;
}
