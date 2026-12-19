// Two impls can lend from `Both`, so `Both: Lend<?K>` settles nothing before
// the borrow coerces; `K = &u8` from the argument has no impl (rustc E0277).
trait Lend<B> {
    fn lend(&self) -> &B;
}
impl<T> Lend<T> for T {
    fn lend(&self) -> &T {
        self
    }
}
struct Both(u8);
impl Lend<u8> for Both {
    fn lend(&self) -> &u8 {
        &self.0
    }
}
fn holds<A: Lend<K>, K>(stored: &A, _key: &K) -> bool {
    let _ = stored.lend();
    true
}
fn main() {
    let value = 3u8;
    let key = &value;
    let _ = holds(&Both(3), &key);
}
