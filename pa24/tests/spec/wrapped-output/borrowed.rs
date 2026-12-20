trait Run {
    type Output;
    fn run(self) -> Self::Output;
}
struct Deferred<F>(F);
impl<R, F: FnOnce() -> R> Run for Deferred<F> {
    type Output = R;
    fn run(self) -> Self::Output {
        (self.0)()
    }
}
struct Wrapped<T>(T);
struct Counter(u32);
impl Counter {
    fn value(&self) -> u32 {
        self.0
    }
}
fn run<R, F: Run<Output = R>>(f: F) -> Wrapped<R> {
    Wrapped(f.run())
}
fn count(value: u32) -> u32 {
    let counter = Counter(value);
    let output = run(Deferred(|| &counter));
    output.0.value()
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    if count(42) != 42 {
        let _ = fail(0);
    }
}
