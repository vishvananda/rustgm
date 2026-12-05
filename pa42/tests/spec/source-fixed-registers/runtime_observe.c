#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <cpuid.h>
uint32_t obs_eax(uint32_t,uint32_t),obs_ebx(uint32_t,uint32_t),obs_ecx(uint32_t,uint32_t),obs_edx(uint32_t,uint32_t),obs_ordinary(void);
int32_t obs_signed(int32_t);
uint32_t obs_overlap(void),obs_reverse(void);
static void check(uint32_t leaf,uint32_t sub_leaf) {
    uint32_t a,b,c,d;
    __cpuid_count(leaf,sub_leaf,a,b,c,d);
    printf("%u %u %u %u ",obs_eax(leaf,sub_leaf)==a,obs_ebx(leaf,sub_leaf)==b,obs_ecx(leaf,sub_leaf)==c,obs_edx(leaf,sub_leaf)==d);
}
static int preserved(void) {
    register uint64_t saved __asm__("rbx") = UINT64_C(0x123456789abcdef0);
    __asm__ volatile("" : "+r"(saved));
    (void)obs_ebx(0,0);
    __asm__ volatile("" : "+r"(saved));
    return saved == UINT64_C(0x123456789abcdef0);
}
void obs_stream(uintptr_t,int32_t);
uint64_t obs_narrow(uint64_t);
static void streams(void) {
    const int32_t inputs[4] = {0, -1, INT32_MIN, INT32_MAX};
    for (unsigned i=0;i<4;i++) {
        struct {int32_t before,value,after;} buffer = {123,456,789};
        obs_stream((uintptr_t)&buffer.value,inputs[i]);
        __asm__ volatile("sfence" ::: "memory");
        printf("%d ",buffer.before==123 && buffer.value==inputs[i] && buffer.after==789);
    }
    printf("%d\n",obs_narrow(UINT64_C(0xfedcba9887654321))==UINT64_C(0x87654321));
}
uint32_t obs_discarded_fixed(uint32_t value);
uint8_t *obs_discarded_pointer(uint8_t *value);
static void discarded_writes(void) {
    uint8_t byte = 77;
    uint32_t value = obs_discarded_fixed(UINT32_C(0xfedcba98));
    int same = obs_discarded_pointer(&byte) == &byte;
    printf("%08" PRIx32 " %d %d\n", value, same, byte == 77);
}
uint32_t obs_raw(uint32_t value);
uint32_t obs_const_value(void);
uint64_t obs_symbol(void);
uint32_t obs_static_value(void);
void rg_source_asm_target(void);
uint64_t obs_sysv_clobber(uint64_t);
uint64_t obs_win64_clobber(uint64_t);
uint32_t obs_output_only(uint32_t);
uint8_t obs_narrow_fixed(uint8_t, uint16_t, uint16_t *);
float obs_fixed_vector(float);
float obs_discard_vector(float);
double obs_scalar_vector(double);
uint64_t obs_high_byte(uint64_t);
uint16_t obs_word_view(uint16_t);
uint32_t obs_labelled_paths(uint32_t);
uint32_t obs_labelled_jump(uint32_t);
uint32_t obs_labelled_output(uint32_t);
uint32_t obs_assembler_comments(uint32_t);
void obs_stop(void);
int main(void) {
    check(0,0);
    check(7,0);
    check(7,1);
    printf("%d %u %d %u %u ",obs_signed(-2),obs_ordinary(),preserved(),obs_overlap(),obs_reverse());
    streams();
    discarded_writes();
    printf("%" PRIu32 "\n", obs_raw(41));
    printf("%" PRIu32 "\n", obs_const_value());
    printf("%d %" PRIu32 "\n", obs_symbol() == (uintptr_t)&rg_source_asm_target, obs_static_value());
    printf("%016" PRIx64 " %016" PRIx64 "\n",
           obs_sysv_clobber(UINT64_C(0xfedcba9876543210)),
           obs_win64_clobber(UINT64_C(0x123456789abcdef0)));
    printf("%08" PRIx32 "\n", obs_output_only(UINT32_C(0x87654321)));
    uint16_t hi;
    uint8_t lo = obs_narrow_fixed(UINT8_C(0xfc), UINT16_C(0xfffd), &hi);
    printf("%u %u %.2f %.2f %.2f\n", (unsigned)lo, (unsigned)hi,
           obs_fixed_vector(2.5f), obs_discard_vector(2.5f), obs_scalar_vector(3.75));
    printf("%016" PRIx64 " %u\n", obs_high_byte(UINT64_C(0x123456789abc1234)),
           (unsigned)obs_word_view(UINT16_C(0xfffc)));
    printf("%u %u %u %u %u %u %u\n",
           obs_labelled_paths(23), obs_labelled_paths(29), obs_labelled_paths(0),
           obs_labelled_jump(0), obs_labelled_jump(5), obs_labelled_output(0),
           obs_labelled_output(5));
    printf("%" PRIu32 "\n", obs_assembler_comments(32));
    fflush(stdout);
    obs_stop();
    return 99;
}
