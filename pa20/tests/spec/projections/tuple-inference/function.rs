trait Width {
    fn width() -> u8;
}

impl Width for u8 {
    fn width() -> u8 {
        1
    }
}

impl Width for u16 {
    fn width() -> u8 {
        2
    }
}

trait Item {
    type First;
}
impl<T: Width> Item for (T,) {
    type First = T;
}

enum Slot<T> {
    Stored(T),
    Width(u8),
}
fn slot<T: Width>() -> Slot<(T,)> {
    Slot::Width(T::width())
}

fn size<I: Item<First = u16>>(s: Slot<I>) -> u8 {
    match s {
        Slot::Stored(_) => 0,
        Slot::Width(n) => n,
    }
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
    let s = slot();
    check(size(s) == 2);
}
