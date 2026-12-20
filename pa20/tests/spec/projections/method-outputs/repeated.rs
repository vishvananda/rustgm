enum View<T> {
    Some(T),
    None,
}
trait Change<T> {
    type Output;
    fn change(self) -> Self::Output;
}
impl<A, B> Change<B> for View<A> {
    type Output = View<(B, B)>;
    fn change(self) -> Self::Output {
        View::None
    }
}
fn f<A, B>(x: View<A>) -> View<(B, A)> {
    x.change()
}
fn main() {}
