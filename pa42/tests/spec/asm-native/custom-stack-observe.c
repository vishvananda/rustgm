#include <stdio.h>
#include <stddef.h>

extern size_t rg_probe_stack(size_t bytes);

void rg_observe_stack(void) {
    size_t short_frame = rg_probe_stack(64);
    size_t multi_page_frame = rg_probe_stack(8192 + 96);
    printf("%zu %zu\n", short_frame, multi_page_frame);
}

#ifdef ORACLE_MAIN
int main(void) {
    rg_observe_stack();
    return 0;
}
#endif
