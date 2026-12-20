trait Tag<I> {
    type Value;
}
enum Holder<T> {
    Empty,
    Item(T),
}
impl<T> Tag<u8> for Holder<T> {
    type Value = T;
}
impl<H> Tag<u16> for H {
    type Value = u8;
}
fn source<T>() -> impl Tag<u8, Value = T> {
    Holder::<T>::Empty
}
fn read<V: Tag<u16, Value = u8>>(_v: V) {}
fn main() {
    read(source::<u32>());
}
