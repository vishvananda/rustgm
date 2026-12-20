trait Storage {
    type Item;
}
struct View<T>(T);
impl<T> Storage for View<&mut T> {
    type Item = T;
}
struct Row<S, A = <S as Storage>::Item>
where
    S: Storage<Item = A>,
{
    data: S,
    first: A,
}
type Mut<'a, T> = Row<View<&'a mut T>>;
struct Slot<T>(T);
trait Consume<X> {}
fn build<A, F>(_f: F)
where
    F: for<'a> Consume<Mut<'a, (Slot<A>, Slot<A>)>>,
{
}
fn main() {}
