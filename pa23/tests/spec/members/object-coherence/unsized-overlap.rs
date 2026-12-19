trait Trait {}
trait Access<T> {}
impl<T: ?Sized> Trait for &T {}
impl<T> Trait for &dyn Access<T> {}
fn main() {}
