#include <unistd.h>

extern "C" void rg_through(void (*callback)());
extern "C" void rg_boundary();
extern "C" void rg_double();
extern "C" void rg_result(bool return_normally);
extern "C" void trace(unsigned char byte) { (void)write(STDOUT_FILENO, &byte, 1); }
extern "C" void foreign_raise() { throw 42; }

struct Guard { unsigned char byte; };
extern "C" Guard foreign_guard(bool return_normally) {
    if (!return_normally)
        throw 42;
    return Guard{'P'};
}

static void normal() {}
int main(int count, char **words) {
    if (count != 2)
        return 1;
    switch (words[1][0]) {
      case 'n':
        rg_through(normal);
        return 0;
      case 'r':
        rg_result(true);
        return 0;
      case 'f':
        try {
            rg_result(false);
        } catch (int value) {
            return value == 42 ? 42 : 4;
        }
        return 5;
      case 'b':
        try {
            rg_boundary();
        } catch (...) {
            return 6;
        }
        return 2;
      case 'd':
        try {
            rg_double();
        } catch (...) {
            return 6;
        }
        return 3;
      default:
        try {
            rg_through(foreign_raise);
        } catch (int value) {
            return value == 42 ? 42 : 4;
        }
        return 5;
    }
}
