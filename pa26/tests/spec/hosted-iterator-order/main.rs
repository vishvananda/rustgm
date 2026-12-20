#[cfg(not(wrong))]
trait Order: Copy {}
#[cfg(wrong)]
trait Order {}
impl Order for u32 {}

trait Record {
    type Order: Order;
    fn read(&self, order: Self::Order) -> u32;
}

trait Format {
    type Order: Order;
    type Record: Record<Order = Self::Order>;
}

fn decode<R: Record>(r: &R, order: R::Order) -> u32 {
    r.read(order)
}

enum Reader<'a, F: Format> {
    Values(std::slice::Iter<'a, F::Record>, F::Order),
    End,
}

impl<F: Format> Iterator for Reader<'_, F> {
    type Item = u32;
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Reader::Values(i, order) => i.next().map(|r| decode(r, *order)),
            Reader::End => None,
        }
    }
}

struct Numeric;
impl Format for Numeric {
    type Order = u32;
    type Record = u32;
}

impl Record for u32 {
    type Order = u32;
    fn read(&self, order: u32) -> u32 {
        *self + order
    }
}

fn main() {
    let mut iter = Reader::<Numeric>::Values([4u32, 5].iter(), 12);
    assert_eq!(iter.next(), Some(16));
    assert_eq!(iter.next(), Some(17));
    assert_eq!(iter.next(), None);
}
