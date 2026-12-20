enum View<T> {
    Some(T),
    None,
}
trait Change<T> {
    type Output;
    fn change(self) -> Self::Output;
}
impl<A, B> Change<B> for View<A> {
    type Output = View<(B, A)>;
    fn change(self) -> Self::Output {
        View::None
    }
}
fn f<A, B>(x: View<A>) -> View<(B, A)> {
    x.change()
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let converted: View<(u8, u32)> = f(View::Some(42u32));
    match converted {
        View::None => (),
        View::Some(_) => {
            let _ = fail(0);
        }
    }
}
