// No premise names `KeySizeUser` for `T`, so `<T as KeySizeUser>::KeySize`
// selects the blanket impl, whose condition `T: InnerUser` follows from
// `T: Wrap`. The parameter's type normalizes below a reference, a field
// and an aggregate, as an argument, a dereferenced copy and a result.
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

trait Wrap: InnerUser + Sized {
    fn wrap(inner: Self::Inner) -> Self;
}

impl<T> KeySizeUser for T
where
    T: InnerUser,
{
    type KeySize = u8;
}

fn take(key: &Array<u8>) -> u8 {
    key.0
}

fn by_reference<T: Wrap>(key: &Key<T>) -> u8 {
    take(key)
}

fn by_copy<T: Wrap>(size: &<T as KeySizeUser>::KeySize) -> u8 {
    *size
}

fn by_value<T: Wrap>(key: Key<T>) -> Array<u8> {
    key
}

fn into_result<T: Wrap>(key: Array<u8>) -> Key<T> {
    key
}

struct S(u16);

impl InnerUser for S {
    type Inner = u16;
}

impl Wrap for S {
    fn wrap(inner: u16) -> S {
        S(inner)
    }
}

fn main() {
    check(by_reference::<S>(&Array(7)) == 7);
    check(by_copy::<S>(&8) == 8);
    check(by_value::<S>(Array(9)).0 == 9);
    check(into_result::<S>(Array(10)).0 == 10);
    check(S::wrap(3).0 == 3);
}
