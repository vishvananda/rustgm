// A crate's associated constants follow its methods in the member inventory.
// `conv` is still a member: its one impl for the receiver settles the open
// trait argument before the field read, beside two impls of a trait with a
// constant.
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

struct Item<'a>(&'a u8);
struct Owned(u8);

impl<'a> Conv<Owned> for Item<'a> {
    fn conv(self) -> Owned {
        Owned(*self.0)
    }
}

trait Step {
    const STEP: u8;
}

struct Map<F>(F);

impl<F: Step> Step for Map<F> {
    const STEP: u8 = F::STEP + 1;
}

impl<'a> Step for Item<'a> {
    const STEP: u8 = 1;
}

fn step<I: Step>(_: &I) -> u8 {
    I::STEP
}

fn run<'a>(item: Item<'a>) -> u8 {
    let map = Map(Item(item.0));
    step(&map) + (map.0).conv().0
}

fn main() {
    let x = 5u8;
    check(run(Item(&x)) == 7);
}
