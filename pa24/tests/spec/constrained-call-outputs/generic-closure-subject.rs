enum Maybe<T> {
    Some(T),
    None,
}
use Maybe::{None, Some};
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct Summary {
    median: u8,
}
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
fn measure(n: u8) -> Maybe<Summary> {
    Some(Summary { median: n })
}
fn benchmark<T>(_input: T, n: u8) -> u8 {
    // The closure's type names `T`, so `Guard<{closure}>: Call` is not a
    // closed goal; its implementation still fixes `R` before the match.
    let result = run(Guard(|| measure(n)));
    match result {
        Some(Some(summary)) => summary.median,
        _ => 0,
    }
}
fn main() {
    check(benchmark(7u16, 4) == 4);
    check(benchmark((), 9) == 9);
}
