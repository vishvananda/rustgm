struct Scope<'a>(fn(&'a ()));
impl<'a> Scope<'a> {
    fn spawn<F: FnOnce(&Scope<'a>) + 'static>(&self, f: F) {
        f(self)
    }
}
fn noop(_: &()) {}
fn in_place<'a, F: FnOnce(&Scope<'a>) -> R, R>(f: F) -> R {
    f(&Scope(noop))
}
fn work<T>(_: T) {}
fn split<T>(left: T, right: T) -> T {
    in_place(|scope| {
        scope.spawn(move |_| work(left));
        right
    })
}
fn main() {
    let (x, y) = (5u8, 9u8);
    let _ = 1 / ((*split(&x, &y) == 9) as u8);
}
