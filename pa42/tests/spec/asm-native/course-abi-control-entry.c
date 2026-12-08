void rg_observe_clobber(void);

/* The source-program oracle has no Rust entry point. */
__attribute__((weak)) int main(void) {
    rg_observe_clobber();
    return 0;
}
