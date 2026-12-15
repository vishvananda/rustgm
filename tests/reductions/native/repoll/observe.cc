
#include <cstdio>
#include <cstdlib>
extern "C" void rg_probe(bool);
extern "C" void rg_foreign_step(unsigned char) {}
extern "C" void rg_record_suspend_event(unsigned char event) {
    std::printf("%u\n", unsigned(event));
    std::fflush(stdout);
}
extern "C" void rg_observe() {
    rg_probe(std::getenv("RUSTGM_REPOLL")[0] == '1');
}
__attribute__((weak)) int main() {
    rg_observe();
    return 0;
}
