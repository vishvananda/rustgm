trait Callable<A> {
    fn call(&self, input: A) -> bool;
}
trait Pred<T> {
    fn test(&self, value: &T) -> bool;
}
struct Always;
impl<A> Callable<A> for Always {
    fn call(&self, _input: A) -> bool {
        false
    }
}
impl<T> Pred<T> for Always {
    fn test(&self, _value: &T) -> bool {
        true
    }
}
// `Always` implements `Callable<(&'a T,)>` for every `'a`, so both headers
// apply to `Always`.
impl<T, F> Pred<T> for F
where
    F: for<'a> Callable<(&'a T,)>,
{
    fn test(&self, value: &T) -> bool {
        self.call((value,))
    }
}
fn main() {}
