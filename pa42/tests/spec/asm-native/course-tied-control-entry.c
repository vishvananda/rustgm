void rg_observe_tied(void);

/* The source-program oracle has no Rust entry point. */
__attribute__((weak)) int main(void) {
    rg_observe_tied();
    return 0;
}
