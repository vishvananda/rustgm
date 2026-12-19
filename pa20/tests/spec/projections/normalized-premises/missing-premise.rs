trait Dup: Sized {
    fn dup(&self) -> Self;
}
trait Iter {
    type Item;
}
trait Make<T> {
    fn make(value: T) -> Self;
}
trait HasPair<I>: Sized {
    type Pairs: Make<I> + Iter<Item = Self>;
}
struct Pairs<I> {
    iter: I,
}
impl<I> Make<I> for Pairs<I> {
    fn make(iter: I) -> Self {
        Pairs { iter }
    }
}
impl<I, A> Iter for Pairs<I>
where
    I: Iter<Item = A>,
    A: Dup,
{
    type Item = (A, A);
}
// Without `I::Item: Dup` the adapter's item bound is not established.
impl<I, A> HasPair<I> for (A, A)
where
    I: Iter<Item = A>,
{
    type Pairs = Pairs<I>;
}
fn main() {}
