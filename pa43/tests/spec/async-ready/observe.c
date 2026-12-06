#include <inttypes.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>

extern uint8_t rg_poll_byte(void);
extern uint32_t rg_poll_word(uint64_t);
extern void rg_drop_word(uint64_t);
extern bool rg_poll_flag(void);
extern double rg_poll_float(float, double);
extern unsigned __int128 rg_poll_wide(void);
extern void rg_drop_suspending_future(uint8_t, uint8_t);
extern void rg_resume_suspending_future(uint8_t);
extern void rg_cancel_suspending_future(uint8_t);
extern void rg_resume_with_saved_local(uint8_t, uint8_t);
extern void rg_poll_two_awaits(uint8_t, uint8_t);
extern void rg_poll_branched(uint8_t, bool);
extern void rg_poll_then_branch(uint8_t, bool);
extern void rg_poll_branch_between(uint8_t, bool);
extern void rg_poll_alternate_awaits(uint8_t, bool);
extern void rg_resume_with_saved_pair(uint8_t, uint8_t, uint8_t);
extern void rg_resume_with_owned_capture(uint8_t, uint8_t, uint8_t);
extern void rg_poll_branched_ready(_Bool, uint8_t, uint8_t);
extern void rg_repoll_finished(void);
extern void rg_poll_generic_ready(uint8_t, uint32_t);
extern void rg_poll_const_specializations(uint8_t);
extern void rg_poll_saved_fields(uint8_t, uint8_t);
extern void rg_poll_saved_choice(uint8_t, uint8_t, bool);
extern void rg_poll_repeated_site(uint8_t, uint8_t, uint8_t);
extern void rg_poll_saved_index(uint8_t);
extern void rg_poll_saved_pointer(uint8_t *, uint8_t);
extern void rg_poll_guarded_choice(uint8_t, bool);
extern void rg_poll_saved_snapshot(uint8_t *, bool);
extern void rg_poll_async_blocks(void);
extern void rg_poll_moved_async_block(uint8_t);
extern void rg_poll_awaiting_arguments(uint8_t *);
extern void rg_poll_generic_suspending(uint8_t, uint32_t);
extern void rg_poll_authored_child(uint8_t);
extern void rg_poll_authored_suspension(uint8_t);

void rg_record_dormant_event(uint8_t event) {
    printf("dormant %" PRIu8 "\n", event);
}

void rg_record_suspend_event(uint8_t event) {
    printf("suspend %" PRIu8 "\n", event);
}

void rg_report_generic_ready(uint8_t small, uint8_t tag, uint32_t wide, uint8_t other) {
    printf("generic %" PRIu8 " %" PRIu8 " %" PRIu32 " %" PRIu8 "\n", small, tag, wide, other);
}

void rg_check_future_caller(uint32_t line) {
    if (line == 0) {
        _Exit(21);
    }
}

static void record_abort(int signal_number) {
    _Exit(signal_number == SIGABRT ? 17 : 18);
}

static void check_aborts(void (*operation)(void)) {
    const pid_t child = fork();
    if (child < 0) {
        exit(EXIT_FAILURE);
    }
    if (child == 0) {
        if (freopen("/dev/null", "w", stderr) == NULL ||
            signal(SIGABRT, record_abort) == SIG_ERR) {
            _Exit(18);
        }
        operation();
        _Exit(19);
    }
    int status;
    if (waitpid(child, &status, 0) != child || !WIFEXITED(status) || WEXITSTATUS(status) != 17) {
        exit(EXIT_FAILURE);
    }
}

static void poll_bad_index(void) {
    rg_poll_saved_index(UINT8_C(3));
}

void rg_observe_ready(void) {
    const unsigned __int128 wide = rg_poll_wide();
    printf("%u %" PRIu32 " %d %.2f %" PRIu64 " %" PRIu64 "\n",
           (unsigned)rg_poll_byte(), rg_poll_word(UINT64_C(8294967315)), rg_poll_flag(),
           rg_poll_float(1.25f, 1.25), (uint64_t)(wide >> 64), (uint64_t)wide);
    rg_drop_word(UINT64_MAX);
    printf("%" PRIu32 " %.2f\n",
           rg_poll_word(UINT64_C(4294967305)), rg_poll_float(-0.5f, 3.75));
    rg_drop_suspending_future(UINT8_C(7), UINT8_C(47));
    rg_resume_suspending_future(UINT8_C(47));
    rg_cancel_suspending_future(UINT8_C(83));
    rg_resume_with_saved_local(UINT8_C(83), UINT8_C(47));
    rg_poll_two_awaits(UINT8_C(83), UINT8_C(47));
    rg_poll_branched(UINT8_C(47), true);
    rg_poll_branched(UINT8_C(47), false);
    rg_poll_then_branch(UINT8_C(47), true);
    rg_poll_then_branch(UINT8_C(47), false);
    rg_poll_branch_between(UINT8_C(47), true);
    rg_poll_branch_between(UINT8_C(47), false);
    rg_poll_alternate_awaits(UINT8_C(47), true);
    rg_poll_alternate_awaits(UINT8_C(47), false);
    rg_resume_with_saved_pair(UINT8_C(83), UINT8_C(9), UINT8_C(47));
    rg_resume_with_owned_capture(UINT8_C(58), UINT8_C(17), UINT8_C(62));
    rg_poll_branched_ready(1, UINT8_C(60), UINT8_C(12));
    rg_poll_branched_ready(0, UINT8_C(60), UINT8_C(12));
    rg_poll_generic_ready(UINT8_C(17), UINT32_C(258));
    rg_poll_const_specializations(UINT8_C(47));
    rg_poll_saved_fields(UINT8_C(47), UINT8_C(83));
    rg_poll_saved_choice(UINT8_C(47), UINT8_C(83), true);
    rg_poll_saved_choice(UINT8_C(47), UINT8_C(83), false);
    rg_poll_repeated_site(UINT8_C(47), UINT8_C(17), UINT8_C(13));
    rg_poll_generic_suspending(UINT8_C(17), UINT32_C(258));
    rg_poll_authored_child(UINT8_C(47));
    rg_poll_authored_suspension(UINT8_C(47));
    rg_poll_saved_index(UINT8_C(0));
    rg_poll_saved_index(UINT8_C(2));
    check_aborts(poll_bad_index);
    puts("bounds abort");
    uint8_t memory[] = {11, 83, 19};
    rg_poll_saved_pointer(&memory[1], UINT8_C(47));
    printf("pointer %u %u %u\n", (unsigned)memory[0], (unsigned)memory[1], (unsigned)memory[2]);
    rg_poll_guarded_choice(UINT8_C(19), true);
    rg_poll_guarded_choice(UINT8_C(8), true);
    rg_poll_guarded_choice(UINT8_C(13), false);
    memory[1] = 83;
    rg_poll_saved_snapshot(&memory[1], true);
    printf("snapshot %u %u %u\n", (unsigned)memory[0], (unsigned)memory[1], (unsigned)memory[2]);
    memory[1] = 83;
    rg_poll_saved_snapshot(&memory[1], false);
    printf("snapshot ready %u\n", (unsigned)memory[1]);
    rg_poll_async_blocks();
    rg_poll_moved_async_block(85);
    uint8_t source = 83;
    rg_poll_awaiting_arguments(&source);
    check_aborts(rg_repoll_finished);
    puts("repoll abort");
}

__attribute__((weak)) int main(void) {
    rg_observe_ready();
    return 0;
}
