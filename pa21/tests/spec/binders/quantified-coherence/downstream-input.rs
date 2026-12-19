trait Callable<A> {
    fn call(&self, input: A) -> bool;
}
trait Pred<T> {
    fn test(&self, value: &T) -> bool;
}
struct Always;
impl<T> Pred<T> for Always {
    fn test(&self, _value: &T) -> bool {
        true
    }
}
// A downstream crate owns `&'a Local` for its own `Local` and may implement
// `Callable<&'a Local>` for `Always`, so the premise remains possible.
impl<T, F> Pred<T> for F
where
    F: for<'a> Callable<&'a T>,
{
    fn test(&self, value: &T) -> bool {
        self.call(value)
    }
}
fn main() {}
