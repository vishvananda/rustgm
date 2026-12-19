trait Iter {
    type Item;
}
trait Build {
    type Out;
    fn build(&self) -> Self::Out;
}
// The normalized premise `A: Build` holds, but shorthand still names only
// the bounds written on `A`, and none are.
fn built<I, A>(value: &A) -> A::Out
where
    I: Iter<Item = A>,
    I::Item: Build,
{
    value.build()
}
fn main() {}
