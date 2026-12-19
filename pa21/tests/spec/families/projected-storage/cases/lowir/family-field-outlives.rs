// An initializer's reference to `Array<T, M>` requires the field type
// `<M as Size>::Storage<T>` to outlive `'a`. No bound states it, but every
// input of that application does: `M: 'static` through `Unsigned`, and
// `T: 'a` from the implementation's header type.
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

trait Split<M> {
    const PART: usize;
}

impl<'a, T, M: Size> Split<M> for &'a T {
    const PART: usize = (M::LEN, Slot::<&'a Array<T, M>>::Empty).0;
}

struct Two;

impl Unsigned for Two {
    const LEN: usize = 2;
}

impl Size for Two {
    type Storage<T> = [T; 2];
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
    let part = Slot::Full(<&u8 as Split<Two>>::PART);
    check(match part {
        Slot::Full(value) => value == 2,
        Slot::Empty => false,
    });
}
