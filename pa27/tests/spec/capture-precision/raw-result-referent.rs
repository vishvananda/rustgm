// A reference read through the raw pointer still bounds a borrow taken
// through that reference: the closure's result lives only as long as `'a`,
// so the caller cannot return it as `'static`.
fn apply<T, U, F: FnMut(T) -> U>(input: T, mut f: F) -> U {
    f(input)
}

fn leak<'a>(pointer: *const &'a u8) -> &'static u8 {
    let value = apply(0u8, |_| unsafe { &**pointer });
    value
}

fn main() {
    let x = 7u8;
    let reference = &x;
    let _ = leak(&reference);
}
