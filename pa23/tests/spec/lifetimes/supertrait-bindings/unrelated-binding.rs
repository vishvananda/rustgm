//! A binding whose result names no reference implies nothing. The trait's own
//! `T: 'a` is not implied for its objects.
trait It {
    type Item;
}
trait Tr<'a, T: 'a>: It<Item = u8> {
    fn n(&self) -> u8;
}
pub fn g<'a, T>(x: &(dyn Tr<'a, T> + 'a)) -> u8 {
    x.n()
}
fn main() {}
