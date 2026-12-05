#include <cxxabi.h>

extern "C" void rg_unwind_cleanup(void (*callback)(), void (*cleanup)());
extern "C" void rg_unwind_catch(void (*callback)(), void (*handler)(void *));

static int cleanups;
static int payload;

static void normal() {}
static void raise() { throw 42; }
static void cleanup() { ++cleanups; }
static void catch_payload(void *exception) {
    auto *value = static_cast<int *>(__cxxabiv1::__cxa_begin_catch(exception));
    payload = *value;
    __cxxabiv1::__cxa_end_catch();
}

int main() {
    rg_unwind_cleanup(normal, cleanup);
    rg_unwind_catch(normal, catch_payload);
    if (cleanups != 0 || payload != 0)
        return 1;
    try {
        rg_unwind_cleanup(raise, cleanup);
        return 2;
    } catch (int value) {
        if (value != 42 || cleanups != 1)
            return 3;
    }
    rg_unwind_catch(raise, catch_payload);
    return payload == 42 && cleanups == 1 ? 0 : 4;
}
