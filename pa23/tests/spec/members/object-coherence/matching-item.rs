trait Read {
    type Item;
}
trait Access {}

impl<T: ?Sized + Read<Item = u16>> Access for &T {}
impl Access for &dyn Read<Item = u16> {}

fn main() {}
