trait Convert<T> {}
impl Convert<u16> for u8 {}
struct Pair<A: Convert<B>, B>(A, B);
fn make<T>() -> T {
    loop {}
}
trait Count {
    fn total(self) -> u16;
}
impl Count for u16 {
    fn total(self) -> u16 {
        self
    }
}
fn infer() {
    let pair: Pair<u8, _> = make();
    let _total = pair.1.total();
}
fn main() {}
