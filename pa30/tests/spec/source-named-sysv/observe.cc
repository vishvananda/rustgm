#include <cstdarg>
#include <cstdio>

struct Pair {
    double real;
    unsigned long long word;
};

extern "C" Pair foreign_pair(Pair value) {
    value.real += 2.0;
    value.word += 11;
    return value;
}

extern "C" int foreign_variadic(int tag, ...) {
    std::va_list args;
    va_start(args, tag);
    const int value = va_arg(args, int);
    const double real = va_arg(args, double);
    va_end(args);
    return tag + value + static_cast<int>(real * 4.0);
}

extern "C" int foreign_unwinding(int tag) {
    if (tag != 0) {
        throw 77;
    }
    return tag + 9;
}

extern "C" Pair pair_direct(Pair);
extern "C" Pair pair_pointer(Pair);
extern "C" int var_direct(int);
extern "C" int var_pointer(int);
extern "C" int through_unwind(int);

int main() {
    const Pair direct = pair_direct({1.25, 5});
    const Pair indirect = pair_pointer({2.5, 7});
    std::printf("%.2f %llu %.2f %llu %d %d\n",
                direct.real, direct.word, indirect.real, indirect.word,
                var_direct(10), var_pointer(10));
    const int normal = through_unwind(0);
    try {
        static_cast<void>(through_unwind(1));
    } catch (int value) {
        std::printf("%d %d\n", normal, value);
        return 0;
    }
    return 1;
}
