// The only implementation of `Grow` for `u8` requires `W<u8>: Grow`, which the
// same blanket implementation reduces to `W<W<u8>>: Grow` without end.
trait Grow {
    fn grow(&self) -> u32;
}
struct W<T>(T);
impl<T> Grow for T
where
    W<T>: Grow,
{
    fn grow(&self) -> u32 {
        1
    }
}
fn main() {
    let x = 1u8;
    let _ = x.grow();
}
