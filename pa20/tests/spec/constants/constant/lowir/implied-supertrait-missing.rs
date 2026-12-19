// Without the supertrait's outlives bound, nothing proves `M: 'a`.
trait Unsigned {
    const BITS: u32;
}

trait Size: Unsigned {}

struct Plain<T, U>(T, U);

enum Slot<T> {
    Full(T),
    Empty,
}

trait Split<M> {
    const PART: u32;
}

impl<'a, T, M: Size> Split<M> for &'a T {
    const PART: u32 = (M::BITS, Slot::<&'a Plain<T, M>>::Empty).0;
}

fn main() {}
