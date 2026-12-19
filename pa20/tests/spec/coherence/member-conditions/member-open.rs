trait Erase {
    type Repr;
}
trait Write {}
impl<T: Erase<Repr = u8>> Write for T {}
impl<T: Erase<Repr = u16>> Write for T {}
fn main() {}
