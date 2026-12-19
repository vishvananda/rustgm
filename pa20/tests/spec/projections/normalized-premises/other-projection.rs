trait Dup: Sized {
    fn dup(&self) -> Self;
}
trait Iter {
    type Item;
}
fn require<T: Dup>(value: &T) -> T {
    value.dup()
}
// `J::Item: Dup` says nothing about `A`, the normal form of `I::Item`.
fn called<I, J, A>(value: &A) -> A
where
    I: Iter<Item = A>,
    J: Iter,
    J::Item: Dup,
{
    require::<A>(value)
}
fn main() {}
