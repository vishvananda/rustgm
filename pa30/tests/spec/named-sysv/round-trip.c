#include <inttypes.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>

struct pair {
    double real;
    uint64_t word;
};

extern struct pair rust_mix(struct pair value);
extern struct pair rust_unwind_abi(struct pair value);

struct pair host_mix(struct pair value) {
    value.real += 0.5;
    value.word += 40;
    return value;
}

int host_variadic(int tag, ...) {
    va_list arguments;
    va_start(arguments, tag);
    const int number = va_arg(arguments, int);
    const double fraction = va_arg(arguments, double);
    va_end(arguments);
    return tag + number + (int)(fraction * 4.0);
}

void report_imports(struct pair direct, struct pair indirect, int var_direct, int var_indirect) {
    printf("%.1f %" PRIu64 " %.1f %" PRIu64 " %d %d\n",
           direct.real, direct.word, indirect.real, indirect.word, var_direct, var_indirect);
}

void check_exports(void) {
    const struct pair direct = rust_mix((struct pair){ 10.5, 50 });
    struct pair (*volatile callback)(struct pair) = rust_unwind_abi;
    const struct pair indirect = callback((struct pair){ 20.5, 60 });
    printf("%.1f %" PRIu64 " %.1f %" PRIu64 "\n",
           direct.real, direct.word, indirect.real, indirect.word);
}
