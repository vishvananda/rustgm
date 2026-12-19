// The selected member is `u8`, not `u16`.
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

fn take(key: &Array<u16>) -> u16 {
    key.0
}

fn build<T: InnerUser>(key: &Key<T>) -> u16 {
    take(key)
}

fn main() {
    check(take(&Array(4)) == 4);
}
