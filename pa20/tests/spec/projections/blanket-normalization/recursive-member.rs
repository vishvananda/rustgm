// crypto-common's shape: the blanket member is the trait's own
// `<T::Inner as KeySizeUser>::KeySize`. Inside `impl<T> Init for T`,
// `Key<Self>` normalizes through the blanket impl to the inner key, which
// the premise `T::Inner: KeyInit` keeps rigid, so the inner constructor
// accepts it.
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

trait KeyInit: KeySizeUser + Sized {
    fn new(key: &Key<Self>) -> Self;
}

trait Wrap: InnerUser + Sized {
    fn wrap(inner: Self::Inner) -> Self;
}

trait Init: KeySizeUser + Sized {
    fn init(key: &Key<Self>) -> Self;
}

impl<T> KeySizeUser for T
where
    T: InnerUser,
    T::Inner: KeySizeUser,
{
    type KeySize = <T::Inner as KeySizeUser>::KeySize;
}

impl<T> Init for T
where
    T: Wrap,
    T::Inner: KeyInit,
{
    fn init(key: &Key<Self>) -> Self {
        Self::wrap(T::Inner::new(key))
    }
}

struct Leaf(u8);

impl KeySizeUser for Leaf {
    type KeySize = u8;
}

impl KeyInit for Leaf {
    fn new(key: &Array<u8>) -> Leaf {
        Leaf(key.0)
    }
}

struct Outer(Leaf);

impl InnerUser for Outer {
    type Inner = Leaf;
}

impl Wrap for Outer {
    fn wrap(inner: Leaf) -> Outer {
        Outer(inner)
    }
}

fn main() {
    let outer = Outer::init(&Array(5));
    check((outer.0).0 == 5);
}
