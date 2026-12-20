struct Maybe<T>(T);
impl<T> Maybe<T> {
    fn map<R, F: FnOnce(T) -> R>(self, f: F) -> Maybe<R> {
        Maybe(f(self.0))
    }
}
struct Word<'a>(&'a u8);
struct Wrap<'a>(Word<'a>);
impl<'a> Wrap<'a> {
    fn get(&self) -> Maybe<&Word<'a>> {
        let later = Maybe(&self.0).map(|v| v as _);
        later
    }
}
fn main() {
    let x = 7u8;
    let w = Wrap(Word(&x));
    let _ = 1 / ((*w.get().0.0 == 7) as u8);
}
