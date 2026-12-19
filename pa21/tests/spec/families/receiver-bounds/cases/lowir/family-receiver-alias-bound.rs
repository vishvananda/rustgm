// A family application whose declared bound implements `IntoIter` keeps
// that trait's associated types rigid, even though the blanket impl's header
// also matches the application. A family bounded only by the blanket impl's
// premise still takes its result from that impl.
trait Iter {
    type Item;
    fn next(&mut self) -> Step<Self::Item>;
}

enum Step<T> {
    Item(T),
    Done,
}

trait IntoIter {
    type Item;
    type IntoIter: Iter<Item = Self::Item>;
    fn into_iter(self) -> Self::IntoIter;
}

impl<I: Iter> IntoIter for I {
    type Item = I::Item;
    type IntoIter = I;
    fn into_iter(self) -> I {
        self
    }
}

trait Size {
    type ArrayType<T: Copy>: IntoIter<Item = T>;
    type Cursor<T: Copy>: Iter<Item = T>;
    fn fill<T: Copy>(value: T) -> Self::ArrayType<T>;
    fn cursor<T: Copy>(value: T) -> Self::Cursor<T>;
}

fn convert<T: Copy, U: Size>(x: U::ArrayType<T>) -> <U::ArrayType<T> as IntoIter>::IntoIter {
    let items: <U::ArrayType<T> as IntoIter>::IntoIter = IntoIter::into_iter(x);
    items
}

fn reopen<T: Copy, U: Size>(x: U::Cursor<T>) -> U::Cursor<T> {
    IntoIter::into_iter(x)
}

struct PairIter<T> {
    items: [T; 2],
    at: usize,
}

impl<T: Copy> Iter for PairIter<T> {
    type Item = T;
    fn next(&mut self) -> Step<T> {
        if self.at < 2 {
            let item = self.items[self.at];
            self.at += 1;
            Step::Item(item)
        } else {
            Step::Done
        }
    }
}

struct Two;

impl Size for Two {
    type ArrayType<T: Copy> = PairIter<T>;
    type Cursor<T: Copy> = PairIter<T>;
    fn fill<T: Copy>(value: T) -> PairIter<T> {
        PairIter {
            items: [value, value],
            at: 0,
        }
    }
    fn cursor<T: Copy>(value: T) -> PairIter<T> {
        PairIter {
            items: [value, value],
            at: 0,
        }
    }
}

fn total<I: Iter<Item = u8>>(mut items: I) -> u32 {
    let mut sum = 0;
    while let Step::Item(item) = items.next() {
        sum += item as u32;
    }
    sum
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
    check(total(convert::<u8, Two>(Two::fill(5u8))) == 10);
    check(total(reopen::<u8, Two>(Two::cursor(4u8))) == 8);
}
