// `T: Wrap` elaborates to the premise `T: KeySizeUser`, which keeps the
// projection rigid as a written bound does.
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

trait Wrap: InnerUser + KeySizeUser {}

impl<T> KeySizeUser for T
where
    T: InnerUser,
{
    type KeySize = u8;
}

fn take(key: &Array<u8>) -> u8 {
    key.0
}

fn build<T: Wrap>(key: &Key<T>) -> u8 {
    take(key)
}

struct S;

impl InnerUser for S {
    type Inner = u8;
}

impl Wrap for S {}

fn main() {
    check(build::<S>(&Array(4)) == 4);
}
