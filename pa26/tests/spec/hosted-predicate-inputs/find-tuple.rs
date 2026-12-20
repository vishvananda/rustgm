trait Consumer<T>: Sized {
    fn split(self) -> (Self, Self);
}
trait Unindexed<T>: Consumer<T> {
    fn left(&self) -> Self;
}
struct Find<'p, P>(&'p P);
impl<'p, T, P: 'p> Consumer<T> for Find<'p, P>
where
    P: Fn(&T, u16) -> bool,
{
    fn split(self) -> (Self, Self) {
        (self.left(), self)
    }
}
impl<'p, T, P: 'p> Unindexed<T> for Find<'p, P>
where
    P: Fn(&T, u16) -> bool,
{
    fn left(&self) -> Self {
        Find(self.0)
    }
}
fn main() {
    let needle = 7u8;
    let pred = |x: &u8, _: u16| *x == needle;
    let (a, b) = Find(&pred).split();
    let _ = 1 / ((a.0)(&7, 9) as u8);
    let _ = 1 / ((!(b.0)(&6, 9)) as u8);
}
