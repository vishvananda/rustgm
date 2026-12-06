#include <stdarg.h>
#include <stdio.h>

extern int observe_varargs(int);

int observed_varargs(int selected, ...) {
    va_list args;
    va_start(args, selected);
    int number = va_arg(args, int);
    double fraction = va_arg(args, double);
    va_end(args);
    return selected + number + (int)(fraction * 4.0);
}

int main(void) {
    printf("%d\n", observe_varargs(10));
    return 0;
}
