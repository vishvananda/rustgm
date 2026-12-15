trait It {
    type Item;
    fn item(&self) -> Self::Item;
}
trait Tr<'a, T: 'a>: It<Item = &'a T> {
    fn n(&self) -> u8;
}
fn main() {}
