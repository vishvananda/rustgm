#include <stdint.h>
#include <stdio.h>

extern uint8_t run(void);

int main(void) {
    printf("%u\n", (unsigned)run());
}
