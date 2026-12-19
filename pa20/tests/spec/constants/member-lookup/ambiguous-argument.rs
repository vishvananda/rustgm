// Two impls for the receiver leave `conv`'s trait argument open at the field
// read, so its type is unknown.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

trait Conv<T> {
    fn conv(self) -> T;
}

struct Item(u8);
struct Owned(u8);
struct Other(u8);

impl Conv<Owned> for Item {
    fn conv(self) -> Owned {
        Owned(self.0 + 1)
    }
}

impl Conv<Other> for Item {
    fn conv(self) -> Other {
        Other(self.0)
    }
}

trait Step {
    const STEP: u8;
}

struct Map<F>(F);

impl<F> Step for Map<F> {
    const STEP: u8 = 2;
}

impl Step for Item {
    const STEP: u8 = 1;
}

fn main() {
    check(Item(5).conv().0 + Item::STEP + <Map<Item> as Step>::STEP == 9);
}
