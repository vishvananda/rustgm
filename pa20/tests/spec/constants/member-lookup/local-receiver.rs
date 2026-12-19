// A local receiver finds the trait method `conv` among a crate's methods and
// the associated constants that follow them.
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

impl Conv<Owned> for Item {
    fn conv(self) -> Owned {
        Owned(self.0 + 1)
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
    let item = Item(5);
    let owned: Owned = item.conv();
    check(owned.0 + Item::STEP + <Map<Item> as Step>::STEP == 9);
    check(Item(6).conv().0 == 7);
}
