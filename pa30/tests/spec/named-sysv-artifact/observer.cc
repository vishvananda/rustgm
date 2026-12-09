#include <cstdint>
#include <cstdio>

struct Pair {
    double real;
    std::uint64_t code;
};

extern "C" Pair use_pair(Pair);
extern "C" int use_unwind(int);

extern "C" int cpp_probe(int code) {
    if (code < 0)
        throw code;
    return code;
}

int main() {
    Pair value = use_pair({3.25, 0x123456789ULL});
    std::printf("%.2f %llx %d\n", value.real, (unsigned long long)value.code, use_unwind(37));
    try {
        use_unwind(-97);
        return 1;
    } catch (int code) {
        std::printf("%d\n", code);
    }
}
