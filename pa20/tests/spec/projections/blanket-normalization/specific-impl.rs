// `u16` is not `InnerUser`, so its own impl does not overlap the blanket
// one. A generic `T` cannot match `u16`'s header and selects the blanket
// impl; the concrete `Key<u16>` selects `u16`'s.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

struct Array<N>(N);

trait KeySizeUser {
    type KeySize;
}

trait InnerUser {
    type Inner;
}

type Key<B> = Array<<B as KeySizeUser>::KeySize>;

impl<T> KeySizeUser for T
where
    T: InnerUser,
{
    type KeySize = u8;
}

impl KeySizeUser for u16 {
    type KeySize = u32;
}

fn take(key: &Array<u8>) -> u8 {
    key.0
}

fn build<T: InnerUser>(key: &Key<T>) -> u8 {
    take(key)
}

fn wide(key: &Key<u16>) -> u32 {
    key.0
}

struct S;

impl InnerUser for S {
    type Inner = u8;
}

fn main() {
    check(build::<S>(&Array(4)) == 4);
    check(wide(&Array(70000)) == 70000);
}
