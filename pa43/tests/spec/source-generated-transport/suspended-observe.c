#include <stdint.h>
#include <stdio.h>

uint32_t resume(uint32_t value);
uint32_t resume_block(uint32_t value);
uint8_t resume_byte(uint8_t saved, uint32_t *left, uint32_t *right);
uint32_t resume_word(uint32_t saved, uint32_t *left, uint32_t *right);

int main(void) {
    if (resume(37) != 37 || resume(UINT32_C(0x80000007)) != UINT32_C(0x80000007)) {
        return 1;
    }
    if (resume_block(29) != 29 || resume_block(UINT32_C(0x8000001f)) != UINT32_C(0x8000001f)) {
        return 1;
    }
    uint32_t left = 41;
    uint32_t right = UINT32_C(0x8000000b);
    if (resume_byte(173, &left, &right) != 173 || left != 41 || right != UINT32_C(0x8000000b)) {
        return 1;
    }
    left = 57;
    right = UINT32_C(0x80000011);
    if (resume_word(UINT32_C(0x80000019), &left, &right) != UINT32_C(0x80000019)
            || left != 57 || right != UINT32_C(0x80000011)) {
        return 1;
    }
    puts("separate client resumed imported functions and async blocks with their saved locals");
    return 0;
}
