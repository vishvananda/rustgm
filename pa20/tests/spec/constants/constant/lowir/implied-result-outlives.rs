// An associated constant's initializer can use a result bound it demands.
// `M::Out: 'static` comes from the member's declared bound, so the reference
// type below is well formed.
trait Tr {
    const BITS: u32;
    type Out: 'static;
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

struct Eight;

impl Tr for Eight {
    const BITS: u32 = 8;
    type Out = u16;
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

fn main() {
    let part = Slot::Full(<&u8 as Split<Eight>>::PART);
    check(match part {
        Slot::Full(value) => value == 8,
        Slot::Empty => false,
    });
}
