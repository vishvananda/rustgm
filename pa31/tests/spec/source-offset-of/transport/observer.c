#include <stddef.h>
#include <stdio.h>

extern size_t ctfe_small(void), ctfe_large(void), native_small(void), native_large(void);

int main(void) {
    printf("%zu %zu %zu %zu\n", ctfe_small(), ctfe_large(), native_small(), native_large());
}
