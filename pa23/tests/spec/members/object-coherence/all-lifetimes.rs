trait Read<'a> {}
trait Access {}

impl<T: ?Sized + for<'a> Read<'a>> Access for &T {}
impl Access for &dyn for<'b> Read<'b> {}

fn main() {}
