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
fn require<T: for<'a> Ready<'a>>() {}
fn check<P: 'static>()
where
    Wrapped<P>: Layout,
{
    require::<<Wrapped<P> as Layout>::Item>();
}
fn main() {
    check::<u8>();
}
