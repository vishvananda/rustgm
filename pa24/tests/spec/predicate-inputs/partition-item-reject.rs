trait Flow {
    type Item;
}
trait Store<T> {
    fn empty() -> Self;
}
trait Split<T> {
    type Left;
    type Right;
}
struct Partition<P>(P);
impl<T, P: Fn(&T) -> bool> Split<T> for Partition<P> {
    type Left = T;
    type Right = T;
}
fn dispatch<I, O, A, B>(_i: I, _op: O) -> (A, B)
where
    I: Flow,
    O: Split<I::Item>,
    A: Store<O::Left>,
    B: Store<O::Right>,
{
    (A::empty(), B::empty())
}
fn partition<I, P, A, B>(i: I, p: P) -> (A, B)
where
    I: Flow,
    P: Fn(&I::Item) -> bool,
    A: Store<I::Item>,
    B: Store<I::Item>,
{
    dispatch(i, Partition(p))
}
struct Items;
impl Flow for Items {
    type Item = u8;
}
struct Count(u16);
impl Store<u16> for Count {
    fn empty() -> Self {
        Count(17)
    }
}
fn main() {
    let (a, b): (Count, Count) = partition(Items, |x| *x == 1);
    let _ = 1 / ((a.0 + b.0 == 34) as u8);
}
