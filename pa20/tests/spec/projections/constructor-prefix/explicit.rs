trait Store {
    type Item;
}
trait Data: Store {}
trait Owned: Data {}
struct Row<S, D, A = <S as Store>::Item>
where
    S: Store<Item = A>,
{
    data: S,
    dim: D,
    first: A,
}
struct Dim<T>(T);
type One = Dim<[usize; 1]>;
trait Dimension {}
impl Dimension for One {}
impl<S, A> Row<S, One>
where
    S: Owned<Item = A>,
{
    fn build(data: S, first: A) -> Self {
        Self::create(data, Dim([1]), first)
    }
}
impl<S, A, D> Row<S, D, A>
where
    S: Owned<Item = A>,
    D: Dimension,
{
    fn create(data: S, dim: D, first: A) -> Self {
        Self { data, dim, first }
    }
}
impl Store for u8 {
    type Item = u16;
}
impl Data for u8 {}
impl Owned for u8 {}
fn fail(n: u8) -> u8 {
    1 / n
}
fn main() {
    let row: Row<u8, One, u16> = Row::<u8, One, u16>::build(42, 7);
    if row.data != 42 || row.first != 7 {
        let _ = fail(0);
    }
}
