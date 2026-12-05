#include <stdio.h>

typedef float Floats __attribute__((vector_size(16)));
typedef double Doubles __attribute__((vector_size(16)));
typedef long long Integers __attribute__((vector_size(16)));

extern Floats rg_echo_floats(Floats values);
extern Doubles rg_echo_doubles(Doubles values);
extern Integers rg_echo_integers(Integers values);
extern Floats rg_echo_via_rust(Floats values);

void rg_observe_simd(void) {
    const Floats f = {1.25f, -2.0f, 3.5f, 4.0f};
    const Doubles d = {5.5, -6.25};
    const Integers i = {7, -8};
    const Floats copied = rg_echo_floats(f);
    const Floats forwarded = rg_echo_via_rust(f);
    const Doubles double_copy = rg_echo_doubles(d);
    const Integers integer_copy = rg_echo_integers(i);
    printf("%.2f %.2f %.2f %.2f %.2f %.2f %lld %lld %.2f\n",
           (double)copied[0], (double)copied[1], (double)copied[2], (double)copied[3],
           double_copy[0], double_copy[1], integer_copy[0], integer_copy[1], (double)forwarded[2]);
}
