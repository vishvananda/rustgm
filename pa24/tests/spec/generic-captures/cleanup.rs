fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct Token<'a>(&'a mut u8);
impl<'a> Drop for Token<'a> {
    fn drop(&mut self) {
        *self.0 += 1;
    }
}
fn take<T>(x: T) {
    let f = move || {
        let _v = x;
    };
    f()
}
fn main() {
    let mut count = 0;
    take(Token(&mut count));
    check(count == 1);
}
