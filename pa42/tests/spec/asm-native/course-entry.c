void rg_observe(void);

/* The source-program oracle has no Rust entry point. */
__attribute__((weak)) int main(void) {
    rg_observe();
    return 0;
}
