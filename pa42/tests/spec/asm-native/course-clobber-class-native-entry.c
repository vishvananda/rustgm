void rg_observe_clobbers(void);

/* The source-program oracle has no Rust entry point. */
__attribute__((weak)) int main(void) {
    rg_observe_clobbers();
    return 0;
}
