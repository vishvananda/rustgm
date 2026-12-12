enum Maybe<T> { Some(T), None }
use Maybe::{Some,None};
// A binding inherited through another supertrait, whose reference is nested
// in its result, still implies `T: 'a`.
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
trait Mid<'a, T: 'a>: It<Item = (u8, Maybe<&'a T>)> {}
trait Tr<'a, T: 'a>: Mid<'a, T> {
    fn n(&self) -> u8;
}
struct S<'a>(&'a u16);
impl<'a> It for S<'a> {
    type Item = (u8, Maybe<&'a u16>);
    fn item(&self) -> (u8, Maybe<&'a u16>) {
        (1, Some(self.0))
    }
}
impl<'a> Mid<'a, u16> for S<'a> {}
impl<'a> Tr<'a, u16> for S<'a> {
    fn n(&self) -> u8 {
        2
    }
}
fn inner<'a, T>(x: &(dyn Tr<'a, T> + 'a)) -> Maybe<&'a T> {
    x.item().1
}
fn main() {
    let v = 7u16;
    let s = S(&v);
    let o: &dyn Tr<'_, u16> = &s;
    check(o.n() == 2);
    match inner(o) {
        Some(r) => check(*r == 7),
        None => check(false),
    }
}
