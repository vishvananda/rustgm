trait Lend {
    type Item<'a> where Self: 'a;
    fn next<'a>(&'a mut self) -> Self::Item<'a>;
}

struct Byte(u8);

impl Lend for Byte {
    type Item<'a> = &'a mut u8;
    fn next<'a>(&'a mut self) -> &'a mut u8 {
        &mut self.0
    }
}

struct Filter<L, F>(L, F);

impl<L: Lend, F: for<'a> FnMut(L::Item<'a>) -> bool> Filter<L, F> {
    fn test(&mut self) -> bool {
        (self.1)(self.0.next())
    }
}

fn filter<L: Lend, F: for<'a> FnMut(L::Item<'a>) -> bool>(lender: L, test: F) -> Filter<L, F> {
    Filter(lender, test)
}

fn main() {
    let ok = filter(Byte(42), |value| *value > 40).test();
    let _ = 1 / (ok as u8);
}
