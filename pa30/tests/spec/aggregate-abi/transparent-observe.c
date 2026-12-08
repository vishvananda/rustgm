#include <inttypes.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

typedef struct { double value; uint64_t mark; } Pair;
typedef struct { Pair item; } Nested;
typedef struct __attribute__((packed)) { uint8_t mark; double value; } Tight;

_Static_assert(sizeof(Pair) == 16 && offsetof(Pair, mark) == 8, "mixed register classes");
_Static_assert(sizeof(Nested) == 16 && _Alignof(Nested) == 8, "nested register classes");
_Static_assert(sizeof(Tight) == 9 && offsetof(Tight, value) == 1, "unaligned MEMORY class");

extern Pair rust_wrapped(Pair);
extern Nested rust_nested(Nested);
extern Tight rust_tight(Tight);

Pair host_wrapped(Pair value) {
    value.value += 1.0;
    value.mark += 10;
    return value;
}
Nested host_nested(Nested value) {
    value.item.value += 2.0;
    value.item.mark += 20;
    return value;
}
Tight host_tight(Tight value) {
    value.mark += 3;
    value.value += 3.0;
    return value;
}

void print_imports(double a, uint64_t b, double c, uint64_t d, uint8_t e, double f) {
    printf("%.1f %" PRIu64 " %.1f %" PRIu64 " %u %.1f\n", a, b, c, d, (unsigned)e, f);
}
void check_exports(void) {
    Pair a = rust_wrapped((Pair){10.5, 100});
    Nested b = rust_nested((Nested){{20.5, 200}});
    Tight c = rust_tight((Tight){30, 30.5});
    print_imports(a.value, a.mark, b.item.value, b.item.mark, c.mark, c.value);
}
