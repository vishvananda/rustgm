// The object's supertrait supplies the forwarded bound for every I.
trait Called<A> {}
trait Parse<I>: Called<(I,)> {}
impl<T: ?Sized + Called<A>, A> Called<A> for &mut T {}
impl<I, F: Called<(I,)>> Parse<I> for F {}
impl<I> Parse<I> for &mut dyn Parse<I> {}
fn main() {}
