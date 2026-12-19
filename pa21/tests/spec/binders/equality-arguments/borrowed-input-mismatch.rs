fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Apply<A> {
    fn apply(&self, input: A) -> u8;
}
struct Pair(u8, u8);
struct First;
impl<'a> Apply<&'a u8> for First {
    fn apply(&self, input: &'a u8) -> u8 {
        *input
    }
}
// The premise settles the input as `&u8`, which `&&Pair` cannot reach.
fn rate<F: for<'a> Apply<&'a u8>>(value: &Pair, f: &F) -> u8 {
    f.apply(&value)
}
fn main() {
    let pair = Pair(3, 9);
    check(rate(&pair, &First) == 3);
}
