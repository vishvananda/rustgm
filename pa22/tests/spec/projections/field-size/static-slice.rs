trait View {
    type Item: ?Sized;
}
struct Wrap<T>(T);
trait Read {
    type Value: Copy;
}
impl<T: View<Item = [u8]>> Read for Wrap<T> {
    type Value = &'static T::Item;
}

fn main() {}
