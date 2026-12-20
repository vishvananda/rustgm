trait Consumer<T>: Sized {
    fn split(self) -> (Self, Self);
}
trait Unindexed<T>: Consumer<T> {
    fn left(&self) -> Self;
}
struct Find<'p, P>(&'p P);
impl<'p, T, P: 'p> Consumer<T> for Find<'p, P>
where
    P: FnMut(&T) -> bool,
{
    fn split(self) -> (Self, Self) {
        (self.left(), self)
    }
}
impl<'p, T, P: 'p> Unindexed<T> for Find<'p, P>
where
    P: FnMut(&T) -> bool,
{
    fn left(&self) -> Self {
        Find(self.0)
    }
}
fn main() {
    let needle = 7u8;
    let pred = |x: &u8| *x == needle;
    let (_a, _b) = Find(&pred).split();
}
