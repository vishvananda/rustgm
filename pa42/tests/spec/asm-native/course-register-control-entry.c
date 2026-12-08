void rg_observe_registers(void);

/* The source-program oracle has no Rust entry point. */
__attribute__((weak)) int main(void) {
    rg_observe_registers();
    return 0;
}
