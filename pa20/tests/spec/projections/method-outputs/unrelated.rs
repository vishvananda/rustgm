enum View<T> {
    Some(T),
    None,
}
trait Change<T> {
    type Output;
    fn change(self) -> Self::Output;
}
impl<A, B> Change<B> for View<A> {
    type Output = View<A>;
    fn change(self) -> Self::Output {
        View::None
    }
}
fn f<A>(x: View<A>) -> View<A> {
    x.change()
}
fn main() {}
