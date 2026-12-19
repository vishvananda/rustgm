enum Maybe<T> {
    Some(T),
    None,
}
use Maybe::{None, Some};
struct Guard<F>(F);
trait Call {
    type Output;
    fn call(self) -> Self::Output;
}
impl<R, F: FnOnce() -> R> Call for Guard<F> {
    type Output = R;
    fn call(self) -> R {
        (self.0)()
    }
}
fn run<C: Call<Output = R>, R>(c: C) -> Maybe<R> {
    Some(c.call())
}
fn benchmark<T>(_input: T, n: u8) -> u8 {
    let result = run(Guard(|| n));
    match result {
        // `R` is `u8`, which has no fields.
        Some(summary) => summary.median,
        None => 0,
    }
}
fn main() {
    let _ = benchmark((), 4);
}
