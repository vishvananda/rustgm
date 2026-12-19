// The zipped adapter's element is inferred from the value it holds, so
// `first` cannot also promise a `u16` for a caller's arbitrary `T`.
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

struct Digits {
    at: u8,
    end: u8,
}

impl Iter for Digits {
    type Item = u8;
    fn next(&mut self) -> Step<u8> {
        if self.at < self.end {
            self.at += 1;
            Step::Item(self.at)
        } else {
            Step::Done
        }
    }
}

impl IntoIter for Digits {
    type Item = u8;
    type IntoIter = Digits;
    fn into_iter(self) -> Digits {
        self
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

fn first<T, I: IntoIter<Item = T>>(source: I) -> (u8, Step<u16>) {
    let mut pairs = source.into_iter().zip(holders());
    match pairs.next() {
        Step::Item((value, holder)) => holder.hold(value),
        Step::Done => (0, Step::Done),
    }
}

fn main() {
    let _ = first(Digits { at: 4, end: 9 });
}
