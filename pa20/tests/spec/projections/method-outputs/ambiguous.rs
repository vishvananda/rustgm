enum View<T> {
    Some(T),
    None,
}
trait Change<T> {
    type Output;
    fn change(self) -> Self::Output;
}
impl<A> Change<u8> for View<A> {
    type Output = View<u8>;
    fn change(self) -> Self::Output {
        View::None
    }
}
impl<A> Change<u16> for View<A> {
    type Output = View<u16>;
    fn change(self) -> Self::Output {
        View::None
    }
}
fn f<A>(x: View<A>) -> View<u16> {
    x.change()
}
fn main() {}
