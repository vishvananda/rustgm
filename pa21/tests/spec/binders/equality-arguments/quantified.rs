fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Score {
    fn score(&self) -> u8;
}
impl Score for u8 {
    fn score(&self) -> u8 {
        *self
    }
}
trait Apply<A> {
    type Out;
    fn apply(&self, input: A) -> Self::Out;
}
struct Pair(u8, u8);
struct First;
impl<'a> Apply<&'a Pair> for First {
    type Out = u8;
    fn apply(&self, input: &'a Pair) -> u8 {
        input.0
    }
}
// `X` occurs only in a quantified equality. The caller's premise for every
// `'a` determines it, because the result does not mention `'a`.
fn rate<T, F, X>(value: &T, f: &F) -> u8
where
    F: for<'a> Apply<&'a T, Out = X>,
    X: Score,
{
    f.apply(value).score()
}
fn rate_twice<T, F, X>(value: &T, f: &F) -> u8
where
    F: for<'a> Apply<&'a T, Out = X>,
    X: Score,
{
    rate(value, f) + rate(value, f)
}
trait Get {
    type Output;
    fn get(&self) -> &Self::Output;
}
trait Pick: Get {
    fn pick<F, X>(&self, f: &F) -> u8
    where
        F: for<'a> Apply<&'a Self::Output, Out = X>,
        X: Score,
    {
        f.apply(self.get()).score()
    }
    fn pick_again<F, X>(&self, f: &F) -> u8
    where
        F: for<'a> Apply<&'a Self::Output, Out = X>,
        X: Score,
    {
        self.pick(f)
    }
}
struct Holder(Pair);
impl Get for Holder {
    type Output = Pair;
    fn get(&self) -> &Pair {
        &self.0
    }
}
impl Pick for Holder {}
fn main() {
    check(rate_twice(&Pair(3, 9), &First) == 6);
    check(Holder(Pair(7, 1)).pick_again(&First) == 7);
}
