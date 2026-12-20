enum View<T> {
    Some(T),
    None,
}
trait Change<T> {
    type Output;
    fn change(self) -> Self::Output;
}
impl<A, B> Change<B> for View<A> {
    type Output = View<B>;
    fn change(self) -> Self::Output {
        View::None
    }
}
fn f() -> View<u8> {
    View::None.change()
}
fn main() {}
