#include <stdio.h>

void imported_label(void) __asm__("rg.data.0");

void imported_label(void) {
    puts("called the exact import");
}
