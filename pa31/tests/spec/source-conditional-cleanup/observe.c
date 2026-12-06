#include <stdint.h>
#include <stdio.h>

extern uint8_t run(void);
extern uint8_t folded(void);

int main(void) {
    printf("%u %u\n", (unsigned)run(), (unsigned)folded());
}
