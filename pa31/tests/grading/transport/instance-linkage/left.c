#include <stdint.h>

extern uint32_t first(void);
extern uint32_t second(void);
#ifdef BOTH_CLIENTS
extern uint32_t third(void);
#endif

int main(void) {
#ifdef BOTH_CLIENTS
    if (third() != 33) return 1;
#endif
    return first() != 11 || second() != 22;
}
