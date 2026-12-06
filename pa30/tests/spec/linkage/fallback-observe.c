#include <stdio.h>

extern float requested_first(float, float) __asm__("rg.rem.f32");
extern float requested_second(float, float) __asm__("rg.internal.0.rg.rem.f32");
extern float rg_observed_remainder(float, float);

void rg_observe_spelling(void) {
    printf("%.1f %.1f %.1f\n", (double)rg_observed_remainder(6.0f, 4.0f),
           (double)requested_first(6.0f, 4.0f), (double)requested_second(6.0f, 4.0f));
}
