trait Source {
    type Item;
    fn head(self) -> Self::Item;
}

struct Input<F>(u8, F);

impl<F: Fn(u8) -> bool> Source for Input<F> {
    type Item = u8;
    fn head(self) -> u8 {
        if (self.1)(self.0) { self.0 } else { 0 }
    }
}

fn make(f: impl Fn(u8) -> bool) -> impl Source<Item = u8> {
    Input(42, f)
}

trait Append<T> {
    fn add<I: Source<Item = T>>(&mut self, items: I);
}

struct Slot(u16);

impl Append<u16> for Slot {
    fn add<I: Source<Item = u16>>(&mut self, items: I) {
        self.0 = items.head();
    }
}

impl<'a> Append<&'a u16> for Slot {
    fn add<I: Source<Item = &'a u16>>(&mut self, items: I) {
        self.0 = *items.head();
    }
}

fn main() {
    let mut slot = Slot(0);
    let take = 42u8;
    slot.add(make(|x| x == take));
    if slot.0 != 42 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
