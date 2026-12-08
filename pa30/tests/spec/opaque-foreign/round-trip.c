#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>

typedef struct Handle Handle;
struct Handle {
    uint32_t value;
    uint32_t guard;
};

typedef struct {
    const Handle *first;
    const Handle *second;
} Pair;

static const Handle entries[2] = {{37, 101}, {59, 113}};

const Handle *host_handle(bool second) {
    return &entries[second];
}

uint32_t host_value(const Handle *handle) {
    return handle->value;
}

void observe_imports(uint32_t left, uint32_t right, bool distinct) {
    printf("%u %u %u\n", (unsigned)left, (unsigned)right, (unsigned)distinct);
}

extern const Handle *rust_pick(Pair, bool);

void observe_exports(void) {
    const Pair reordered = {&entries[1], &entries[0]};
    const Handle *(*pick)(Pair, bool) = rust_pick;
    const Handle *first = pick(reordered, false);
    const Handle *second = pick(reordered, true);
    printf("%u %u %u %u\n", (unsigned)first->guard, (unsigned)second->guard,
           (unsigned)(first == &entries[1]), (unsigned)(second == &entries[0]));
}
