#include <stdint.h>
#include <stdio.h>

const uint8_t present_data = 71;
uint8_t present_callback(uint8_t input) {
    return input + 9;
}

extern uintptr_t read_present(void);
extern uintptr_t read_absent(void);
extern uint8_t run_present(uint8_t);
extern uint8_t run_absent(uint8_t);

int main(void) {
    const uint8_t *pointer = (const uint8_t *)read_present();
    if (pointer != &present_data || read_absent() != 0) {
        return 1;
    }
    printf("%u %u %u\n", (unsigned)*pointer, (unsigned)run_present(33),
           (unsigned)run_absent(33));
    return 0;
}
