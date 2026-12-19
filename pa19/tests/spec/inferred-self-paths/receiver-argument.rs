// A method's receiver is an ordinary argument of the path: `&s` decides
// Self for `<_>::get`.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Get {
    fn get(&self) -> u8;
}
struct S(u8);
impl Get for S {
    fn get(&self) -> u8 {
        self.0
    }
}
fn main() {
    let s = S(4);
    check(<_>::get(&s) == 4);
}
