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
trait Get {
    type Output;
    fn get(&self) -> Self::Output;
}
// The equality's input is a rigid projection. It normalizes to itself, so
// the caller's premise for the same projection fixes `X`.
trait Pick: Get {
    fn pick<F, X>(&self, f: &F) -> u8
    where
        F: Call<Self::Output, Out = X>,
        X: Score,
    {
        f.call(self.get()).score()
    }
    fn pick_again<F, X>(&self, f: &F) -> u8
    where
        F: Call<Self::Output, Out = X>,
        X: Score,
    {
        self.pick(f)
    }
}
fn pair<T, F, X>(value: &T, f: &F) -> u8
where
    T: Get,
    F: Call<(T::Output, u8), Out = X>,
    X: Score,
{
    f.call((value.get(), 1)).score()
}
fn pair_again<T, F, X>(value: &T, f: &F) -> u8
where
    T: Get,
    F: Call<(T::Output, u8), Out = X>,
    X: Score,
{
    pair(value, f)
}
struct Holder(u8);
impl Get for Holder {
    type Output = u8;
    fn get(&self) -> u8 {
        self.0
    }
}
impl Pick for Holder {}
struct Add;
impl Call<u8> for Add {
    type Out = u8;
    fn call(&self, input: u8) -> u8 {
        input + 1
    }
}
impl Call<(u8, u8)> for Add {
    type Out = u8;
    fn call(&self, input: (u8, u8)) -> u8 {
        input.0 + input.1 + 2
    }
}
fn main() {
    check(Holder(4).pick_again(&Add) == 5);
    check(pair_again(&Holder(4), &Add) == 7);
}
