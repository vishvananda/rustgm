//! An object's binding requirements are required where its type is written,
//! not only implied: nothing here gives `T: 'a`.
trait It {
    type Item;
}
trait Tr<'a, T: 'a>: It<Item = &'a T> {
    fn n(&self) -> u8;
}
pub fn f<'a, T>() -> u8 {
    let x: Option<&(dyn Tr<'a, T> + 'a)> = None;
    match x {
        Some(o) => o.n(),
        None => 0,
    }
}
fn main() {}
