trait Source {
    type Value;
}
impl Source for u8 {
    type Value = u16;
}
struct Pair<A: Source<Value = B>, B>(A, B);
fn make<T>() -> T {
    loop {}
}
fn check() {
    let p: Pair<_, _> = make();
    let _: u8 = p.0;
}
fn main() {}
