#include <stdint.h>

extern uint32_t first(void);
extern uint32_t third(void);

int main(void) {
    return first() != 11 || third() != 33;
}
