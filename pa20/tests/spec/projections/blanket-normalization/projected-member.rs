// The blanket impl's member is another projection, which stays rigid
// under the caller's premise `T::Inner: Sized2`.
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

fn take<I: Sized2>(key: &Array<I::Size>) -> &Array<I::Size> {
    key
}

fn build<T: InnerUser>(key: &Key<T>) -> &Array<<T::Inner as Sized2>::Size>
where
    T::Inner: Sized2,
{
    take::<T::Inner>(key)
}

struct Byte;

impl Sized2 for Byte {
    type Size = u8;
}

struct S;

impl InnerUser for S {
    type Inner = Byte;
}

fn main() {
    let key = Array(9u8);
    check(build::<S>(&key).0 == 9);
}
