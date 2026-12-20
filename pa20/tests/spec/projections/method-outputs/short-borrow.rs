enum View<T> {
    Some(T),
    None,
}
trait Change<T> {
    type Output;
    fn change(self) -> Self::Output;
}
impl<'a, A, B> Change<B> for View<&'a A> {
    type Output = View<&'a B>;
    fn change(self) -> Self::Output {
        View::None
    }
}
enum Row<'a, A> {
    Borrowed(View<&'a A>),
    Empty,
}
impl<'a, A, B> Change<B> for Row<'a, A> {
    type Output = Row<'a, B>;
    fn change(self) -> Self::Output {
        match self {
            Row::Borrowed(view) => Row::Borrowed(view.change()),
            Row::Empty => Row::Empty,
        }
    }
}
fn main() {}
