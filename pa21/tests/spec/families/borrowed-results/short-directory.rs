trait Header: 'static {}
impl Header for u32 {}
impl Header for u64 {}
struct Directory<'a, H: Header>(&'a H);
struct Entry<'a, 's, H: Header>(&'s Directory<'a, H>);
trait Named {
    fn value(&self) -> u32;
}
impl<H: Header> Named for Entry<'_, '_, H> {
    fn value(&self) -> u32 {
        7
    }
}
trait Lookup {
    type Item<'s>: Named
    where
        Self: 's;
    fn get(&self) -> Self::Item<'_>;
}
impl<'a, H: Header> Lookup for Directory<'a, H> {
    type Item<'s>
        = Entry<'a, 's, H>
    where
        Self: 's;
    fn get(&self) -> Self::Item<'_> {
        Entry(self)
    }
}
fn main() {
    let directory = Directory(&11);
    let previous = directory.get();
    let n = previous.value();
    let _: &'static Directory<'_, u32> = previous.0;
    let _selected: Entry<'_, '_, u32> = directory.get();
    let _ = 1u32 / ((n == 7) as u32);
}
