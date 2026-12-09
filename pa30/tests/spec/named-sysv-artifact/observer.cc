#include <cstdint>
#include <cstdio>

extern "C" double echo_real(double, std::uint64_t);
extern "C" std::uint64_t echo_code(double, std::uint64_t);
extern "C" int use_unwind(int);

extern "C" int cpp_probe(int code) {
    if (code < 0)
        throw code;
    return code;
}

#ifdef RUSTGM_CLIENT_BINARY
extern "C" int __wrap_main() {
#else
int main() {
#endif
    const auto real = echo_real(3.25, 0x123456789ULL);
    const auto code = echo_code(3.25, 0x123456789ULL);
    std::printf("%.2f %llx %d\n", real, (unsigned long long)code, use_unwind(37));
    try {
        use_unwind(-97);
        return 1;
    } catch (int code) {
        std::printf("%d\n", code);
    }
    return 0;
}
