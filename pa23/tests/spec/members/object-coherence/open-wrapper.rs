// Selecting the wrapper's forwarding impl creates a second obligation
// for the object inside it. Its principal is still known.
trait Called<A> {}
trait Parse<I> {}
struct Handle<'a, T: ?Sized>(&'a mut T);

impl<T: ?Sized + Called<A>, A> Called<A> for Handle<'_, T> {}
impl<I, F: Called<(I,)>> Parse<I> for F {}
impl<I> Parse<I> for Handle<'_, dyn Parse<I> + '_> {}

fn main() {}
