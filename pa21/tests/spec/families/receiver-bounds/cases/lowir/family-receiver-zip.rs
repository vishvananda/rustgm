// `source.into_iter()` on an `Array<T, U>` has the type
// `<U::ArrayType<T> as IntoIter>::IntoIter`. The body has no premise for its
// parent `U::ArrayType<T>: IntoIter`; the family's declared bound proves it,
// and that member's own `Iter<Item = Self::Item>` bound with the family's
// `Item = T` gives the zipped item `T` while the other adapter's element is
// still open. `holder.hold(value)` then finds the inherent method.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

trait Iter {
    type Item;
    fn next(&mut self) -> Step<Self::Item>;
    fn zip<U: IntoIter>(self, other: U) -> Zip<Self, U::IntoIter>
    where
        Self: Sized,
    {
        Zip(self, other.into_iter())
    }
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

struct Zip<A, B>(A, B);

impl<A: Iter, B: Iter> Iter for Zip<A, B> {
    type Item = (A::Item, B::Item);
    fn next(&mut self) -> Step<(A::Item, B::Item)> {
        match (self.0.next(), self.1.next()) {
            (Step::Item(a), Step::Item(b)) => Step::Item((a, b)),
            _ => Step::Done,
        }
    }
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
        self.0.into_iter()
    }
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

struct Pair<T>([T; 2]);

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

struct Holder<T> {
    index: u8,
    kept: Step<T>,
}

impl<T> Holder<T> {
    fn hold(mut self, value: T) -> (u8, Step<T>) {
        self.kept = Step::Item(value);
        (self.index, self.kept)
    }
}

#[allow(dead_code)]
struct Holders<T> {
    count: u8,
    unused: Step<T>,
}

impl<T> Iter for Holders<T> {
    type Item = Holder<T>;
    fn next(&mut self) -> Step<Holder<T>> {
        self.count += 1;
        Step::Item(Holder {
            index: self.count,
            kept: Step::Done,
        })
    }
}

impl<T> IntoIter for Holders<T> {
    type Item = Holder<T>;
    type IntoIter = Holders<T>;
    fn into_iter(self) -> Holders<T> {
        self
    }
}

fn holders<T>() -> Holders<T> {
    Holders {
        count: 0,
        unused: Step::Done,
    }
}

fn first<T: Copy, U: Size>(source: Array<T, U>) -> (u8, Step<T>) {
    let mut pairs = source.into_iter().zip(holders());
    match pairs.next() {
        Step::Item((value, holder)) => holder.hold(value),
        Step::Done => (0, Step::Done),
    }
}

fn main() {
    match first(Array::<u8, Two>(Two::fill(6u8))) {
        (index, Step::Item(value)) => check(index == 1 && value == 6),
        (_, Step::Done) => check(false),
    }
}
