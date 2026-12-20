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
trait Ready<'a> {}
impl<'a, T: 'a> Ready<'a> for T {}
trait Read: Sized + for<'a> Ready<'a> {
    fn read(&self) -> u8;
}
impl<T: Layout + 'static> Read for Record<T> {
    fn read(&self) -> u8 {
        17
    }
}
fn check<P: 'static>(value: &Record<Wrapped<P>>) -> u8
where
    Wrapped<P>: Layout,
{
    value.read()
}
fn main() {
    let value = Record::<Wrapped<u8>> { value: 19 };
    let _ = 1 / ((check(&value) == 17) as u8);
}
