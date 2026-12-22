trait Read<T> {}
trait Pair<T>: Read<(T,)> + Read<u8> {}
trait Access {}

impl<T: ?Sized + Read<(u16,)>> Access for &mut T {}
impl Access for &mut dyn Pair<u16> {}

fn main() {}
