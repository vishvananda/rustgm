enum View<T> {
    Some(T),
    None,
}
trait Storage {
    type Item;
}
impl<A> Storage for View<&A> {
    type Item = A;
}
impl<A> Storage for Row<'_, A> {
    type Item = A;
}
trait Change<T>: Storage {
    type Output: Storage<Item = T>;
    fn change(self) -> Self::Output;
}
impl<'a, A: 'a, B: 'a> Change<B> for View<&'a A> {
    type Output = View<&'a B>;
    fn change(self) -> Self::Output {
        View::None
    }
}
enum Row<'a, A> {
    Borrowed(View<&'a A>),
    Empty,
}
impl<'a, A: 'a, B: 'a> Change<B> for Row<'a, A> {
    type Output = Row<'a, B>;
    fn change(self) -> Self::Output {
        match self {
            Row::Borrowed(view) => Row::Borrowed(view.change()),
            Row::Empty => Row::Empty,
        }
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let n = 42u32;
    let row = Row::Borrowed(View::Some(&n));
    let converted: Row<'_, u8> = Change::<u8>::change(row);
    match converted {
        Row::Borrowed(View::None) => (),
        _ => {
            let _ = fail(0);
        }
    }
}
