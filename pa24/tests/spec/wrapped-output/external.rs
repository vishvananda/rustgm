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
fn count(value: &mut u32) -> u32 {
    let output = run(Deferred(|| {
        *value += 1;
        Counter(*value)
    }));
    output.0.value()
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    if count(&mut 41) != 42 {
        let _ = fail(0);
    }
}
