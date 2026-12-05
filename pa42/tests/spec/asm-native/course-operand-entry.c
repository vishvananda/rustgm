void rg_observe_operands(void);

/* The source-program oracle has no Rust entry point. */
__attribute__((weak)) int main(void) {
    rg_observe_operands();
    return 0;
}
