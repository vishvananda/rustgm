trait Call<A> {
    type Out;
    fn call(&self, input: A) -> Self::Out;
}
trait Score {
    fn score(&self) -> u8;
}
fn weigh<'b, F, X>(value: &'b u8, f: &F) -> u8
where
    F: Call<&'b u8, Out = X>,
    X: Score,
{
    f.call(value).score()
}
// The premise covers only `'static` inputs. Matching it equates the call's
// lifetime with `'static`, so `value` would have to outlive the function.
fn weigh_again<'b, F, X>(value: &'b u8, f: &F) -> u8
where
    F: Call<&'static u8, Out = X>,
    X: Score,
{
    weigh(value, f)
}
fn main() {}
