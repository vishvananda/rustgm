// Without `T: InnerUser` the blanket impl's condition fails.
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

fn build<T>(key: &Key<T>) -> u8 {
    take(key)
}

fn main() {
    check(take(&Array(4)) == 4);
}
