//! A binding result `&'a &'b u8` implies `'b: 'a` for the object. The trait's
//! own `'b: 'a` is not implied; `declared-bound-not-implied` checks that.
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
}
trait Tr<'a, 'b: 'a>: It<Item = &'a &'b u8> {
    fn n(&self) -> u8;
}
struct S<'a, 'b>(&'a &'b u8);
impl<'a, 'b> It for S<'a, 'b> {
    type Item = &'a &'b u8;
}
impl<'a, 'b> Tr<'a, 'b> for S<'a, 'b> {
    fn n(&self) -> u8 {
        **self.0
    }
}
fn shorten<'a, 'b>(x: &(dyn Tr<'a, 'b> + 'a), y: &'b u8) -> &'a u8 {
    check(x.n() == 3);
    y
}
fn main() {
    let v = 3u8;
    let r = &v;
    let s = S(&r);
    let o: &dyn Tr<'_, '_> = &s;
    check(*shorten(o, &v) == 3);
}
