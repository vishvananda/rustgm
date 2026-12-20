fn identity<I>() -> impl Fn(I) -> I {
    |x| x
}
fn escape() -> &'static u8 {
    let n = 42u8;
    identity()(&n)
}
fn main() {
    let _ = escape();
}
