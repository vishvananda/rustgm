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
impl<'a> Apply<&'a Pair> for First {
    fn apply(&self, input: &'a Pair) -> u8 {
        input.0 + input.1
    }
}
// The caller's premise holds for every `'a`, so it settles the open input
// as a borrow under a fresh lifetime, and `&&Pair` dereferences to it.
fn rate<F: for<'a> Apply<&'a Pair>>(value: &Pair, f: &F) -> u8 {
    f.apply(&value)
}
fn main() {
    let pair = Pair(3, 9);
    check(rate(&pair, &First) == 12);
}
