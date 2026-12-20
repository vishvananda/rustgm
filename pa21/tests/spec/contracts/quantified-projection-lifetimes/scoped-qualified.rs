trait Layout {
    type Item;
}
struct Wrapped<P>(P);
impl Layout for Wrapped<u8> {
    type Item = u8;
}
struct Record<T: Layout> {
    value: T::Item,
}
trait View<T> {}
trait Borrow: Sized + for<'a> View<&'a Self> {
    fn check(&self) -> u8;
}
impl<'a, T: Layout + 'static> View<&'a Self> for Record<T> {}
impl<T: Layout + 'static> Borrow for Record<T> {
    fn check(&self) -> u8 {
        17
    }
}
fn check<P: 'static>(value: &Record<Wrapped<P>>) -> u8
where
    Wrapped<P>: Layout,
{
    Record::<Wrapped<P>>::check(value)
}
fn main() {
    let value = Record::<Wrapped<u8>> { value: 19 };
    let _ = 1 / ((check(&value) == 17) as u8);
}
