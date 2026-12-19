// The header type no longer mentions `T`, so nothing proves `T: 'a` for
// the field application `<M as Size>::Storage<T>`.
trait Unsigned: 'static {
    const LEN: usize;
}

trait Size: Unsigned {
    type Storage<T>;
}

struct Array<T, U: Size>(U::Storage<T>);

enum Slot<T> {
    Full(T),
    Empty,
}

trait Split<T, M> {
    const PART: usize;
}

impl<'a, T, M: Size> Split<T, M> for &'a () {
    const PART: usize = (M::LEN, Slot::<&'a Array<T, M>>::Empty).0;
}

fn main() {}
