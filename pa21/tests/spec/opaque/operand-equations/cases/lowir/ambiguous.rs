trait View<I> {
    type Tag;
}

enum Tag<T> {
    Empty,
    Value(T),
}

impl<T> View<u8> for Tag<T> {
    type Tag = T;
}

impl<T> View<u16> for Tag<T> {
    type Tag = u8;
}

fn tagged<T>() -> impl View<u8, Tag = T> + View<u16, Tag = u8> {
    Tag::<T>::Empty
}

fn observe<V: View<u16, Tag = u8>>(_: V) {}

fn main() {
    observe(tagged());
}
