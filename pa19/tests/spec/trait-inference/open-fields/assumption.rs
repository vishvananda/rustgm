trait Convert<T> {}
impl Convert<u16> for u8 {}
struct Pair<A: Convert<B>, B>(A, B);
fn make<T>() -> T {
    loop {}
}
fn use_bound<A: Convert<char>>() {
    let _pair: Pair<A, _> = make();
}
fn main() {}
