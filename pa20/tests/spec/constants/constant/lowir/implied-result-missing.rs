// Without the member's outlives bound, nothing proves `M::Out: 'a`.
trait Tr {
    const BITS: u32;
    type Out;
}

enum Slot<T> {
    Full(T),
    Empty,
}

trait Split<M> {
    const PART: u32;
}

impl<'a, T, M: Tr> Split<M> for &'a T {
    const PART: u32 = (M::BITS, Slot::<&'a M::Out>::Empty).0;
}

fn main() {}
