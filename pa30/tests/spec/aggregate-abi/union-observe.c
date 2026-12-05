#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>

typedef union { uint64_t integer; double real; } Mixed;
typedef struct { float first, second; } FloatPair;
typedef union { double real; FloatPair pair; } Floating;
typedef struct { Mixed mixed; double tail; } Wrapped;
typedef union { uint64_t words[3]; Mixed mixed; } Wide;

_Static_assert(sizeof(Mixed) == 8 && _Alignof(Mixed) == 8, "mixed union layout");
_Static_assert(sizeof(Floating) == 8 && _Alignof(Floating) == 8, "floating union layout");
_Static_assert(sizeof(Wrapped) == 16 && _Alignof(Wrapped) == 8, "nested union layout");
_Static_assert(sizeof(Wide) == 24 && _Alignof(Wide) == 8, "memory union layout");

extern Mixed rust_mixed(Mixed, uint64_t);
extern Floating rust_floating(Floating);
extern Wrapped rust_wrapped(Wrapped);
extern Wide rust_wide(Wide);

Mixed host_mixed(Mixed value, uint64_t delta) {
    value.integer += delta;
    return value;
}

Floating host_floating(Floating value) {
    value.real += 1.0;
    return value;
}

Wrapped host_wrapped(Wrapped value) {
    value.mixed.integer += 5;
    value.tail += 5.0;
    return value;
}

Wide host_wide(Wide value) {
    value.words[2] += 1;
    return value;
}

void print_union_imports(uint64_t mixed, double floating, uint64_t head,
                         double tail, uint64_t wide) {
    printf("%" PRIu64 " %.2f %" PRIu64 " %.2f %" PRIu64 "\n", mixed, floating, head, tail, wide);
}

void check_union_exports(void) {
    Mixed mixed = rust_mixed((Mixed){.integer = 400}, 10);
    Floating floating = rust_floating((Floating){.pair = {1.25f, -2.5f}});
    Wrapped wrapped = rust_wrapped((Wrapped){.mixed = {.integer = 500}, .tail = 6.25});
    Wide wide = rust_wide((Wide){.words = {601, 602, 603}});
    printf("%" PRIu64 " %.2f %.2f %" PRIu64 " %.2f %" PRIu64 "\n",
           mixed.integer, (double)floating.pair.first, (double)floating.pair.second,
           wrapped.mixed.integer, wrapped.tail, wide.words[2]);
}
