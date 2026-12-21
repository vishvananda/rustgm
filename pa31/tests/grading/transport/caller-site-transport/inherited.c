#include <stdint.h>
extern uint32_t observed(void);
int main(void) { return observed() == 7 ? 0 : 1; }
