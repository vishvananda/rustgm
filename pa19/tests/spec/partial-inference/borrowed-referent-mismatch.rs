// `A: Lend<K>` settles `K = A` first, and `&&u16` cannot dereference to the
// selected `&u8` (rustc E0308).
trait Lend<B> {
    fn lend(&self) -> &B;
}
impl<T> Lend<T> for T {
    fn lend(&self) -> &T {
        self
    }
}
fn holds<A: Lend<K>, K>(stored: &A, _key: &K) -> bool {
    let _ = stored.lend();
    true
}
fn main() {
    let value = 3u16;
    let key = &value;
    let _ = holds(&3u8, &key);
}
