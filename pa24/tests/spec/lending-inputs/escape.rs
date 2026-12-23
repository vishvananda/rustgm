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

fn twice<L: Lend, F: for<'a> FnMut(L::Item<'a>)>(mut lender: L, mut visit: F) {
    visit(lender.next());
    visit(lender.next());
}

fn main() {
    twice(Byte(20), |value| {
        let _: &'static u8 = value;
    });
}
