// The closure returns a borrow of the captured local `k`, so the caller cannot
// return it as `'static`. The closure's own borrows of `x` and `y` must not
// stand in for the result's lifetime.
fn apply<T, U, F: FnMut(T) -> U>(input: T, mut f: F) -> U {
    f(input)
}

fn lookup() -> &'static u8 {
    let k = 7u8;
    let value = apply(0u8, |_| {
        let x = 1u8;
        let y = &x;
        let z = &y;
        let _ = **z;
        &k
    });
    value
}

fn main() {
    let _ = lookup();
}
