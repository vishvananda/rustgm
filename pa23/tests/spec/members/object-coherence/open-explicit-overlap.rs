// One matching implementation, at I = u8, suffices for a conflict.
trait Called<A> {}
trait Parse<I> {}
impl<T: ?Sized + Called<A>, A> Called<A> for &mut T {}
impl<I, F: Called<(I,)>> Parse<I> for F {}
impl<I> Parse<I> for &mut dyn Parse<I> {}
impl Called<(u8,)> for dyn Parse<u8> {}
fn main() {}
