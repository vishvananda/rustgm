#include <cstdio>

extern "C" void observe_assembly(int, int *, int *);
extern "C" int observe_pointer(int);
extern "C" int assembly_thrower(int which) {
    if (which)
        throw 42;
    return 91;
}

int main() {
    int output = -1;
    int effect = -1;
    observe_assembly(0, &output, &effect);
    std::printf("%d %d\n", output, effect);
    output = effect = -1;
    try {
        observe_assembly(1, &output, &effect);
        return 1;
    } catch (int payload) {
        std::printf("%d %d %d\n", output, effect, payload);
    }
    std::printf("%d\n", observe_pointer(0));
    try {
        observe_pointer(1);
        return 1;
    } catch (int payload) {
        std::printf("%d\n", payload);
    }
}
