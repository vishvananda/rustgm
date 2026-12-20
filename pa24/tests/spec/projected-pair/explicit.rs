struct Input<'a, T>(&'a mut T);
struct Output<'a, T>(&'a mut T);
trait Consumer<T> {
    type Result;
    fn finish(self) -> Self::Result;
}
impl<'a, T> Consumer<T> for Input<'a, T> {
    type Result = Output<'a, T>;
    fn finish(self) -> Self::Result {
        Output(self.0)
    }
}
fn pair<A, B, L: Consumer<A>, R: Consumer<B>>(left: L, right: R) -> (L::Result, R::Result) {
    (left.finish(), right.finish())
}
fn with<T, F: for<'a> FnOnce(Input<'a, T>) -> Output<'a, T>>(value: &mut T, f: F) {
    let result = f(Input(value));
    let _ = result;
}
fn unzip<A, B>(left: &mut A, right: &mut B) {
    with(right, |r| {
        let mut stored = None;
        with(left, |l| {
            let (a, b) = pair(l, r);
            stored = Some(b);
            a
        });
        match stored {
            Some(v) => v,
            None => loop {},
        }
    });
}
fn main() {
    let mut a = 2u8;
    let mut b = 3u16;
    unzip(&mut a, &mut b);
}
