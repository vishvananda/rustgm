use base::{Base, Equal};

// `Equal<T>` requires `T: Flags`; `T: Base` is only its supertrait.
fn next<T: Base>(equal: &Equal<T>) -> u8 {
    equal.inner.flags[equal.inner.index + 1].bits()
}

fn main() {
    let equal = base::equal(&[1u8, 2, 4], 1);
    let _ = next(&equal);
}
