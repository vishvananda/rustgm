// The receiver of the outer projection is a family application. Proving
// its parent application uses the family's declared bound, which supplies
// the outer member's declared bounds for the associated type definition.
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

trait Size {
    type ArrayType<T: Copy>: IntoIter<Item = T>;
    fn fill<T: Copy>(value: T) -> Self::ArrayType<T>;
}

struct Array<T: Copy, U: Size>(U::ArrayType<T>);

impl<T: Copy, U: Size> IntoIter for Array<T, U> {
    type Item = T;
    type IntoIter = <U::ArrayType<T> as IntoIter>::IntoIter;
    fn into_iter(self) -> Self::IntoIter {
        IntoIter::into_iter(self.0)
    }
}

struct Pair<T>([T; 2]);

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

impl<T: Copy> IntoIter for Pair<T> {
    type Item = T;
    type IntoIter = PairIter<T>;
    fn into_iter(self) -> PairIter<T> {
        PairIter {
            items: self.0,
            at: 0,
        }
    }
}

struct Two;

impl Size for Two {
    type ArrayType<T: Copy> = Pair<T>;
    fn fill<T: Copy>(value: T) -> Pair<T> {
        Pair([value, value])
    }
}

fn total<I: IntoIter<Item = u8>>(source: I) -> u32 {
    let mut items: I::IntoIter = source.into_iter();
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
    check(total(Array::<u8, Two>(Two::fill(5u8))) == 10);
}
