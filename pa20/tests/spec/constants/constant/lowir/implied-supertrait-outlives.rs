// An associated constant's initializer can use what its implementation's
// bounds imply. `M: Size` implies `M: 'static` through `Unsigned`, so the
// reference type below is well formed.
trait Unsigned: 'static {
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

struct Eight;

impl Unsigned for Eight {
    const BITS: u32 = 8;
}

impl Size for Eight {}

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
