#include <unistd.h>

extern "C" void replace_branch(bool direct);
extern "C" void trace(unsigned char byte) {
    (void)write(STDOUT_FILENO, &byte, 1);
}

int main(int argc, char **argv) {
    if (argc != 2)
        return 1;
    replace_branch(argv[1][0] == 'd');
}
