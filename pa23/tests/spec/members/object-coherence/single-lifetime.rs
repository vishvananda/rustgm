trait Read<'a> {}
trait Access {}

impl<T: ?Sized + for<'a> Read<'a>> Access for &T {}
impl<'a> Access for &(dyn Read<'a> + 'a) {}

fn main() {}
