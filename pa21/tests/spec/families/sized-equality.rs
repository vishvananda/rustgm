trait View {
    type Item: ?Sized;
}
struct Wrapper<T>(T);
trait Read {
    type Value<X>;
}
impl<T: View<Item = u8>> Read for Wrapper<T> {
    type Value<X> = T::Item;
}

fn main() {}
