fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Sub {
    fn value(self) -> u8;
}
impl Sub for u8 {
    fn value(self) -> u8 {
        self
    }
}
fn main() {
    let x = <u8 as Sub>::value(8);
    check(<u8 as core::ops::Sub>::sub(x, 3) == 5);
}
