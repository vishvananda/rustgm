#include <stdio.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

extern int imported_direct(int status);
extern int imported_indirect(int status);

_Noreturn void leave_process(int status) {
    _Exit(status);
}

static int observed_status(int (*call)(int), int status) {
    pid_t child = fork();
    if (child == 0) {
        call(status);
        _Exit(99);
    }
    int result;
    if (child < 0 || waitpid(child, &result, 0) != child || !WIFEXITED(result)) {
        return -1;
    }
    return WEXITSTATUS(result);
}

int main(void) {
    const int direct = observed_status(imported_direct, 17);
    const int indirect = observed_status(imported_indirect, 23);
    printf("%d %d %d %d\n", imported_direct(0), imported_indirect(0), direct, indirect);
    return 0;
}
