#include <stdint.h>
#include <stdio.h>

extern void inspect_generator(void);

void report_generator(uint8_t first, uint8_t second, uint8_t third, uint8_t fourth) {
    printf("%u %u %u %u\n", (unsigned)first, (unsigned)second, (unsigned)third, (unsigned)fourth);
}

int main(void) {
    inspect_generator();
    return 0;
}
