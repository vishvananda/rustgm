trait Erase {
    type Repr;
}
struct Handle;
impl Erase for u8 {
    type Repr = Handle;
}
trait Write {}
impl<T: Erase<Repr = Handle>> Write for T {}
impl Write for u8 {}
fn main() {}
