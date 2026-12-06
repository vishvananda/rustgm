#include <cstdio>

extern "C" void observe_assembly(int, int *, int *);
static int cleanups;
extern "C" void assembly_cleanup() { ++cleanups; }

extern "C" int assembly_thrower(int which) {
    if (which) {
        throw 42;
    }
    return 91;
}

int main() {
    int output = -1;
    int effect = -1;
    observe_assembly(0, &output, &effect);
    std::printf("%d %d %d\n", output, effect, cleanups);
    output = effect = -1;
    try {
        observe_assembly(1, &output, &effect);
        return 1;
    } catch (int payload) {
        std::printf("%d %d %d %d\n", output, effect, payload, cleanups);
    }
}
