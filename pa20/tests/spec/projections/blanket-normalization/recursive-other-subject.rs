// The blanket member is `T::Inner`'s key, which is not another
// parameter's key.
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
    T::Inner: KeySizeUser,
{
    type KeySize = <T::Inner as KeySizeUser>::KeySize;
}

fn take<I: KeySizeUser>(_key: &Key<I>) {}

fn build<T: InnerUser, U: KeySizeUser>(key: &Key<T>)
where
    T::Inner: KeySizeUser,
{
    take::<U>(key)
}

fn main() {
    check(true);
}
