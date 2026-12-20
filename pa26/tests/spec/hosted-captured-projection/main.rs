#[cfg(not(noncopy))]
trait Order: Copy {}
#[cfg(noncopy)]
trait Order {}
impl Order for u8 {}
trait Format {
    type Order: Order;
    type Header: AsRef<[u8]>;
}
struct Simple;
impl Format for Simple {
    type Order = u8;
    type Header = [u8; 4];
}
struct Table<'a, F: Format> {
    headers: &'a [F::Header],
}
impl<'a, F: Format> Table<'a, F> {
    fn enumerate(&self) -> impl Iterator<Item = (usize, &'a F::Header)> {
        self.headers.iter().enumerate().map(|(i, h)| (i + 1, h))
    }
    fn name(&self, _: F::Order, section: &F::Header) -> Result<&'a [u8], ()> {
        let i = usize::from(section.as_ref()[0] == b'n');
        Ok(self.headers[i].as_ref())
    }
    fn find(&self, order: F::Order, name: &[u8]) -> Option<(usize, &'a F::Header)> {
        self.enumerate()
            .find(|(_, section)| self.name(order, section) == Ok(name))
    }
}
fn main() {
    let headers = [*b"prev", *b"next"];
    let table = Table::<Simple> { headers: &headers };
    assert_eq!(table.find(1, b"next").unwrap().0, 2);
}
