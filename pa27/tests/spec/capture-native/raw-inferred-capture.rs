fn main() {
    let source = 41;
    let mut destination = 0;
    let original = &raw const source;
    let output = &raw mut destination;

    let pointers = || (original, output);
    let (read, write): (*const i32, *mut i32) = pointers();
    unsafe { *write = *read + 1 };
    check(destination == 42);
}
