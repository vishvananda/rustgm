// The associated type declares no `Iter` bound, so an unannotated local of
// that type has no `next` method.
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
    type IntoIter;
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

fn main() {}
