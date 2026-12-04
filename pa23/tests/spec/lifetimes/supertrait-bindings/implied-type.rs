//! The principal's supertrait binding `Item = &'a T` belongs to the object's
//! type. Its result is well-formed, so `dyn Tr<'a, T>` implies `T: 'a`.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait It {
    type Item;
    fn item(&self) -> Self::Item;
}
trait Tr<'a, T: 'a>: It<Item = &'a T> {
    fn n(&self) -> u8;
}
struct S<'a>(&'a u8);
impl<'a> It for S<'a> {
    type Item = &'a u8;
    fn item(&self) -> &'a u8 {
        self.0
    }
}
impl<'a> Tr<'a, u8> for S<'a> {
    fn n(&self) -> u8 {
        *self.0 + 1
    }
}
// Neither signature states `T: 'a`; the object implies it.
fn count<'a, T>(x: &(dyn Tr<'a, T> + 'a)) -> u8 {
    x.n()
}
fn first<'a, T>(x: &(dyn Tr<'a, T> + 'a)) -> &'a T {
    x.item()
}
fn main() {
    let v = 4u8;
    let s = S(&v);
    let o: &dyn Tr<'_, u8> = &s;
    check(count(o) == 5);
    check(*first(o) == 4);
}
