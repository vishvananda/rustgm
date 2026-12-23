trait Convert<T> {}
impl Convert<u16> for u8 {}
struct Pair<A: Convert<B>, B>(A, B);
fn make<T>() -> T {
    loop {}
}
fn infer() {
    let _pair: Pair<u8, _> = make();
    let _nested: &Pair<u8, _> = make();
}
fn main() {
    let mut pair: Pair<u8, _> = Pair(1, 3);
    pair.1 = 300;
    let _check = 1 / ((pair.1 == 300) as u8);
}
