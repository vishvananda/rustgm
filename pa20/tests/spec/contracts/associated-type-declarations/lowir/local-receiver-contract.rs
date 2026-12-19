// An unannotated local whose type is a parameter's associated type uses
// that type's declared bound for method lookup and its item equality for
// the method's result, as an annotated local does.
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

fn total<I: IntoIter<Item = u8>>(source: I) -> u32 {
    let mut items = source.into_iter();
    let mut sum = 0;
    while let Step::Item(item) = items.next() {
        sum += item as u32;
    }
    sum
}

struct Pair([u8; 2]);

struct PairIter {
    items: [u8; 2],
    at: usize,
}

impl Iter for PairIter {
    type Item = u8;
    fn next(&mut self) -> Step<u8> {
        if self.at < 2 {
            let item = self.items[self.at];
            self.at += 1;
            Step::Item(item)
        } else {
            Step::Done
        }
    }
}

impl IntoIter for Pair {
    type Item = u8;
    type IntoIter = PairIter;
    fn into_iter(self) -> PairIter {
        PairIter {
            items: self.0,
            at: 0,
        }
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
    check(total(Pair([2, 3])) == 5);
}
