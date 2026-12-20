enum View<T> {
    Some(T),
    None,
}
trait Change<T> {
    type Output;
    fn change(self) -> Self::Output;
}
trait Marker {}
impl<A, B: Marker> Change<B> for View<A> {
    type Output = View<B>;
    fn change(self) -> Self::Output {
        View::None
    }
}
fn f<A, B: Marker>(x: View<A>) -> View<B> {
    x.change()
}
fn main() {}
