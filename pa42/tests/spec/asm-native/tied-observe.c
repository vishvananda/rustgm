#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

extern uintptr_t rg_pointer_word(const uint32_t *pointer);
extern const uint32_t *rg_word_pointer(uintptr_t word);
extern uintptr_t rg_xmm_pointer_word(const uint32_t *pointer);
extern int32_t rg_signed_word(uint32_t word);

void rg_observe_tied(void) {
    uint32_t value = 17;
    uintptr_t address = (uintptr_t)&value;
    printf("%d %d %d %" PRId32 "\n", rg_pointer_word(&value) == address,
           rg_word_pointer(address) == &value, rg_xmm_pointer_word(&value) == address,
           rg_signed_word(UINT32_MAX - 41));
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_observe_tied();
    return 0;
}
#endif
