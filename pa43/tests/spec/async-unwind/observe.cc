#include <cstdio>
#include <cstdint>
#include <cstdlib>

extern "C" void rg_poll_child(std::uint8_t);

extern "C" void rg_record_suspend_event(std::uint8_t event) {
    std::printf("%u\n", static_cast<unsigned>(event));
}

static int throwing_step = -1;

extern "C" void rg_foreign_step(std::uint8_t step) {
    if (step == throwing_step)
        throw step == 0 ? 41 : 43;
}

static bool observe_failure(int step, int expected) {
    throwing_step = step;
    try {
        rg_poll_child(47);
    } catch (int value) {
        std::printf("caught %d\n", value);
        return value == expected;
    }
    return false;
}

static int observe() {
    rg_poll_child(47);
    return observe_failure(0, 41) && observe_failure(1, 43) ? 0 : 1;
}

extern "C" void rg_unwinding_observe() {
    std::exit(observe());
}

__attribute__((weak)) int main() {
    return observe();
}
