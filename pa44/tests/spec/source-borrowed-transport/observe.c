#include <stdbool.h>
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>

extern uint32_t inspect_borrowed(uint32_t *value, bool cancel);

int main(void) {
    uint32_t retained = 37;
    uint32_t finished = inspect_borrowed(&retained, false);
    uint32_t unchanged = 53;
    uint32_t cancelled = inspect_borrowed(&unchanged, true);
    printf("%" PRIu32 " %" PRIu32 "\n", finished, retained);
    printf("%" PRIu32 " %" PRIu32 "\n", cancelled, unchanged);
    return 0;
}
