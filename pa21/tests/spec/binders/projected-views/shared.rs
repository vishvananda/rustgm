trait Storage {
    type Item;
}
struct View<T>(T);
impl<T> Storage for View<&T> {
    type Item = T;
}
struct Row<S, A = <S as Storage>::Item>
where
    S: Storage<Item = A>,
{
    data: S,
    first: A,
}
type Mut<'a, T> = Row<View<&'a T>>;
struct Slot<T>(T);
trait Consume<X> {
    fn answer() -> u32;
}
struct Read;
impl<T> Consume<Row<View<&T>, T>> for Read {
    fn answer() -> u32 {
        42
    }
}
fn run<A, F>() -> u32
where
    F: for<'a> Consume<Mut<'a, Slot<A>>>,
{
    F::answer()
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    if run::<u32, Read>() != 42 {
        let _ = fail(0);
    }
}
