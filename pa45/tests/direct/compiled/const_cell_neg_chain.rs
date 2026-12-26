fn main() {
    let _: &'static Option<std::cell::Cell<u8>> = &const_cell_dep::S_CHAIN;
}
