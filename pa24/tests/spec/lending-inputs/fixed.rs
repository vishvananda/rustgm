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

fn apply<L: Lend, F: FnOnce(L::Item<'static>)>(lender: L, visit: F) {}

fn main() {}
