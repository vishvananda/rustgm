// The premise `T: KeySizeUser` precedes the blanket impl, so the
// projection stays rigid and is not `u8`.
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

fn take(key: &Array<u8>) -> u8 {
    key.0
}

fn build<T: InnerUser + KeySizeUser>(key: &Key<T>) -> u8 {
    take(key)
}

struct S;

impl InnerUser for S {
    type Inner = u8;
}

fn main() {
    check(build::<S>(&Array(4)) == 4);
}
