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
impl<S, A, D> Row<S, D>
where
    S: Owned<Item = A>,
    D: Dimension,
{
    fn create(data: S, dim: D, first: A) -> Self {
        Self { data, dim, first }
    }
}
struct Slice<'a>(&'a u16);
impl<'a> Store for Slice<'a> {
    type Item = &'a u16;
}
impl Data for Slice<'_> {}
impl Owned for Slice<'_> {}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let number = 42u16;
    let row = Row::<Slice, One, &u16>::build(Slice(&number), &number);
    if *row.first != 42 {
        let _ = fail(0);
    }
}
