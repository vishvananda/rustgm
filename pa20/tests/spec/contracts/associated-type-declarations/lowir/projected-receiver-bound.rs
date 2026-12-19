// An associated type definition can name a projection whose receiver is
// itself a projection. The receiver's declared bound proves its parent
// application, which then supplies the outer member's declared bounds.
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
    type ArrayType: IntoIter<Item = u8>;
    fn make() -> Self::ArrayType;
}

trait Layout {
    type Inner: Size;
}

trait Wrap {
    type Wrapped;
    fn wrap(self) -> Self::Wrapped;
}

struct Holder<I: Iter>(I);

struct Array<U: Size>(U::ArrayType);

impl<U: Size> IntoIter for Array<U> {
    type Item = u8;
    type IntoIter = <U::ArrayType as IntoIter>::IntoIter;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<U: Size> Wrap for Array<U> {
    type Wrapped = Holder<<U::ArrayType as IntoIter>::IntoIter>;
    fn wrap(self) -> Self::Wrapped {
        Holder(self.0.into_iter())
    }
}

struct Forward<U: Size>(U::ArrayType);

impl<U: Size> IntoIter for Forward<U> {
    type Item = <U::ArrayType as IntoIter>::Item;
    type IntoIter = <U::ArrayType as IntoIter>::IntoIter;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

struct Deep<L: Layout>(<L::Inner as Size>::ArrayType);

impl<L: Layout> IntoIter for Deep<L> {
    type Item = u8;
    type IntoIter = <<L::Inner as Size>::ArrayType as IntoIter>::IntoIter;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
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

struct Two;

impl Size for Two {
    type ArrayType = Pair;
    fn make() -> Pair {
        Pair([3, 4])
    }
}

struct Nested;

impl Layout for Nested {
    type Inner = Two;
}

fn total<I: IntoIter<Item = u8>>(source: I) -> u32 {
    let mut items: I::IntoIter = source.into_iter();
    let mut sum = 0;
    while let Step::Item(item) = items.next() {
        sum += item as u32;
    }
    sum
}

fn digits<I: Iter<Item = u8>>(holder: Holder<I>) -> u32 {
    let Holder(mut items) = holder;
    let mut value = 0;
    while let Step::Item(item) = items.next() {
        value = value * 10 + item as u32;
    }
    value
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
    check(total(Array::<Two>(Two::make())) == 7);
    check(total(Forward::<Two>(Two::make())) == 7);
    check(total(Deep::<Nested>(Two::make())) == 7);
    check(digits(Array::<Two>(Two::make()).wrap()) == 34);
}
