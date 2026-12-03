#include <stddef.h>
#include <stdio.h>
struct text { const char *data; size_t length; };
extern struct text POINTERS[14], DEFAULTS[3], CALLABLES[43];
void fill(void);
static void show(struct text name) { printf("%.*s\n", (int)name.length, name.data); }
int main(void) {
    fill();
    for (int i = 0; i < 14; ++i) show(POINTERS[i]);
    for (int i = 0; i < 3; ++i) show(DEFAULTS[i]);
    for (int i = 0; i < 43; ++i) show(CALLABLES[i]);
    return 0;
}
