fn main() {
    let r1: &'static Option<std::cell::Cell<u8>> = &const_cell_dep::N;
    let r2: &'static Option<std::cell::Cell<u8>> = &const_cell_dep::N_CHAIN;
    assert!(r1.is_none() && r2.is_none());
    println!("const_cell ok");
}
