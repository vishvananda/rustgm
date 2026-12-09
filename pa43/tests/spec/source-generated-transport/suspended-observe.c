#include <stdint.h>
#include <stdio.h>

uint32_t resume(uint32_t value);
uint32_t resume_block(uint32_t value);
uint8_t resume_byte(uint8_t saved, uint32_t *left, uint32_t *right);
uint32_t resume_word(uint32_t saved, uint32_t *left, uint32_t *right);
uint8_t block_byte(uint8_t saved, uint8_t *copy, uint32_t *value);
uint32_t block_word(uint32_t saved, uint32_t *copy, uint32_t *value);
uint32_t resume_partial(uint32_t *first, uint32_t *second);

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
    uint8_t byte = 0;
    uint32_t value = 0;
    if (block_byte(173, &byte, &value) != 173 || byte != 173 || value != UINT32_C(0x80000023)) {
        return 1;
    }
    uint32_t word = 0;
    value = 0;
    if (block_word(UINT32_C(0x800000e1), &word, &value) != UINT32_C(0x800000e1)
            || word != UINT32_C(0x800000e1) || value != UINT32_C(0x80000041)) {
        return 1;
    }
    uint32_t first = 37;
    uint32_t second = UINT32_C(0x80000047);
    if (resume_partial(&first, &second) != 71 || first != 37 || second != UINT32_C(0x80000047)) {
        return 1;
    }
    puts("separate client resumed imported functions and async blocks with their saved locals");
    return 0;
}
