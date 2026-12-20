trait Convert<S> {
    fn convert(s: S) -> Self;
}
trait View {}
struct Owned(u8);
impl Convert<&u8> for Owned {
    fn convert(s: &u8) -> Self {
        Owned(*s)
    }
}
enum Holder<T: ?Sized> {
    Ready(u8),
    Pointer(*const T),
}
impl Convert<Owned> for Holder<dyn View> {
    fn convert(s: Owned) -> Self {
        Holder::Ready(s.0)
    }
}
impl Convert<&u8> for Holder<dyn View + '_> {
    fn convert(s: &u8) -> Self {
        <Holder<dyn View + 'static> as Convert<Owned>>::convert(Owned::convert(s))
    }
}
fn main() {
    let value: Holder<dyn View> = Holder::convert(&17u8);
    if let Holder::Ready(n) = value {
        let _ = 1 / ((n == 17) as u8);
    }
}
