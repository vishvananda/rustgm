// The blanket impl is the only candidate, but its condition
// `T::Inner: Sized2` does not follow from `T: InnerUser`.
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

trait Sized2 {
    type Size;
}

impl<T> KeySizeUser for T
where
    T: InnerUser,
    T::Inner: Sized2,
{
    type KeySize = <T::Inner as Sized2>::Size;
}

fn take(key: &Array<u8>) -> u8 {
    key.0
}

fn build<T: InnerUser>(key: &Key<T>) -> u8 {
    take(key)
}

fn main() {
    check(take(&Array(4)) == 4);
}
