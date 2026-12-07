#include <stdint.h>
#include <stdio.h>

uint32_t resume(uint32_t value);

int main(void) {
    if (resume(37) != 37 || resume(UINT32_C(0x80000007)) != UINT32_C(0x80000007)) {
        return 1;
    }
    puts("separate client resumed the imported future after pending");
    return 0;
}
