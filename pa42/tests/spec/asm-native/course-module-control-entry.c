void rg_observe_module_assembly(void);

/* The source-program oracle has no Rust entry point. */
__attribute__((weak)) int main(void) {
    rg_observe_module_assembly();
    return 0;
}
