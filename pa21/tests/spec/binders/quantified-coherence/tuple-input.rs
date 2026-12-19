fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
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
// `Always` has no `Callable` implementation. The trait is local and no
// downstream crate owns the tuple argument, so none can be added. The premise
// fails for `'a = 'static`, so it fails for every `'a` and the headers are
// disjoint.
impl<T, F> Pred<T> for F
where
    F: for<'a> Callable<(&'a T,)>,
{
    fn test(&self, value: &T) -> bool {
        self.call((value,))
    }
}
struct Even;
impl<'a> Callable<(&'a u8,)> for Even {
    fn call(&self, input: (&'a u8,)) -> bool {
        *input.0 % 2 == 0
    }
}
fn main() {
    check(Always.test(&3u8));
    check(Even.test(&4u8));
    check(!Even.test(&5u8));
}
