struct Pair<T, U>(T, U);
impl<T, U> Pair<T, U> {
    fn map<L, F: FnOnce(T) -> L>(self, f: F) -> Pair<L, U> {
        Pair(f(self.0), self.1)
    }
    fn right<R, F: FnOnce(U) -> R>(self, f: F) -> Pair<T, R> {
        Pair(self.0, f(self.1))
    }
}
struct View<'a, T>(&'a T);
trait Build<'a, T> {
    fn build(value: &'a T) -> Self;
}
impl<'a, T> Build<'a, T> for View<'a, T> {
    fn build(value: &'a T) -> Self {
        View(value)
    }
}
fn join<'a>(left: &'a u8, right: &'a u8) -> Pair<View<'a, u8>, View<'a, u8>> {
    Pair(left, right)
        .map(|_| {
            let local = 2u8;
            View::build(&local)
        })
        .right(|v| View::build(v))
}
fn main() {
    let pair = join(&20u8, &22);
    let _ = 1 / ((*pair.0.0 + *pair.1.0 == 42) as u8);
}
