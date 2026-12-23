trait Convert<T> {}
impl Convert<u16> for u8 {}
struct Pair<A: Convert<B>, B>(A, B);
fn make<T>() -> T {
    loop {}
}
impl Convert<char> for u8 {}
fn main() {
    let _pair: Pair<u8, _> = make();
}
