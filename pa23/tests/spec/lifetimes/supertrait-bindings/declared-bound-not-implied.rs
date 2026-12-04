//! The trait's own `'b: 'a` is not implied for its objects when no binding
//! result requires it.
trait It {
    type Item;
}
trait Tr<'a, 'b: 'a>: It<Item = u8> {
    fn n(&self) -> u8;
}
pub fn shorten<'a, 'b>(x: &(dyn Tr<'a, 'b> + 'a), y: &'b u8) -> &'a u8 {
    let _ = x;
    y
}
fn main() {}
