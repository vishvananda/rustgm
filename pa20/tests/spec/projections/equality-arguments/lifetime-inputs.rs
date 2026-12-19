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
trait Call<A> {
    type Out;
    fn call(&self, input: A) -> Self::Out;
}
trait Forward<A>: Call<A> {}
trait Lend<'x> {
    type Out;
    fn lend(&self, input: &'x u8) -> Self::Out;
}
struct Wrap<'a>(&'a u8);
struct Double;
impl<'a> Call<&'a u8> for Double {
    type Out = u8;
    fn call(&self, input: &'a u8) -> u8 {
        *input * 2
    }
}
impl<'a> Forward<&'a u8> for Double {}
impl<'x> Lend<'x> for Double {
    type Out = u8;
    fn lend(&self, input: &'x u8) -> u8 {
        *input + 10
    }
}
struct Bump;
impl<'a> Call<Wrap<'a>> for Bump {
    type Out = u8;
    fn call(&self, input: Wrap<'a>) -> u8 {
        *input.0 + 1
    }
}
// `X` occurs only in the equality, whose input names the callee's own
// lifetime `'b`. The caller's premise matches the call's projection once the
// call's lifetime argument is equated with the caller's `'b`, so it fixes `X`.
fn weigh<'b, F, X>(value: &'b u8, f: &F) -> u8
where
    F: Call<&'b u8, Out = X>,
    X: Score,
{
    f.call(value).score()
}
fn weigh_again<'b, F, X>(value: &'b u8, f: &F) -> u8
where
    F: Call<&'b u8, Out = X>,
    X: Score,
{
    weigh(value, f) + weigh::<F, X>(value, f)
}
// The member belongs to a supertrait of the written bound.
fn pass<'b, F, X>(value: &'b u8, f: &F) -> u8
where
    F: Forward<&'b u8, Out = X>,
    X: Score,
{
    f.call(value).score()
}
fn pass_again<'b, F, X>(value: &'b u8, f: &F) -> u8
where
    F: Forward<&'b u8, Out = X>,
    X: Score,
{
    pass(value, f)
}
// The lifetime is inside a nominal input.
fn wrap<'b, F, X>(value: Wrap<'b>, f: &F) -> u8
where
    F: Call<Wrap<'b>, Out = X>,
    X: Score,
{
    f.call(value).score()
}
fn wrap_again<'b, F, X>(value: Wrap<'b>, f: &F) -> u8
where
    F: Call<Wrap<'b>, Out = X>,
    X: Score,
{
    wrap(value, f)
}
// The lifetime is the trait's own argument.
fn lend<'b, F, X>(value: &'b u8, f: &F) -> u8
where
    F: Lend<'b, Out = X>,
    X: Score,
{
    f.lend(value).score()
}
fn lend_again<'b, F, X>(value: &'b u8, f: &F) -> u8
where
    F: Lend<'b, Out = X>,
    X: Score,
{
    lend(value, f)
}
fn main() {
    let v = 3u8;
    check(weigh_again(&v, &Double) == 12);
    check(weigh(&v, &Double) == 6);
    check(pass_again(&v, &Double) == 6);
    check(wrap_again(Wrap(&v), &Bump) == 4);
    check(lend_again(&v, &Double) == 13);
}
