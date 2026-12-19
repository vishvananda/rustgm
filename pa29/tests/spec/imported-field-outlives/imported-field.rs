use base::{Equal, Flags};

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

// `Equal<T>` is well formed under `T: Flags`; its fields were proven in `base`.
fn next<T: Flags>(equal: &Equal<T>) -> u8 {
    equal.inner.flags[equal.inner.index + 1].bits()
}

fn main() {
    let equal = base::equal(&[1u8, 2, 4], 1);
    check(next(&equal) == 4);
    check(equal.bits == 2);
}
