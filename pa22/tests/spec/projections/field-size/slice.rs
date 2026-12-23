trait View {
    type Item: ?Sized;
}
struct Pair<T: View<Item = [u8]>>(T::Item, u8);

fn main() {}
