// Proving `W<u8>: Grow` needs `W<W<u8>>: Grow`, then `W<W<W<u8>>>: Grow`, and
// so on without end. A trait work budget per item must still stop the search.
trait Grow {
    fn grow(&self) -> u32;
}
struct W<T>(T);
impl<T> Grow for W<T>
where
    W<W<T>>: Grow,
{
    fn grow(&self) -> u32 {
        1
    }
}
fn main() {
    let _ = W(1u8).grow();
}
