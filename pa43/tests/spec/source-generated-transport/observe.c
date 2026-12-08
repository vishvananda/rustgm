#include <stdint.h>
#include <stdio.h>

uint32_t poll_word(uint32_t value);
uint8_t poll_byte(uint8_t value);

int main(void) {
    if (poll_word(41) != 41 || poll_word(UINT32_C(0x80000007)) != UINT32_C(0x80000007)) {
        return 1;
    }
    if (poll_byte(173) != 173 || poll_byte(255) != 255) {
        return 1;
    }
    puts("separate client polled both generated future instances");
    return 0;
}
