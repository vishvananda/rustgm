trait Convert<T> {}
impl Convert<u16> for u8 {}
struct Pair<A: Convert<B>, B>(A, B);
fn make<T>() -> T {
    loop {}
}
fn main() {
    let _read = |p: Pair<u8, _>| {
        let _v = p.1;
    };
}
