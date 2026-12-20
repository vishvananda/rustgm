fn make<I>(n: u8) -> impl Fn(&I) -> (&I, u8) {
    move |x| (x, n)
}
fn escape() -> &'static u8 {
    let n = 42u8;
    make(2)(&n).0
}
fn main() {
    let _ = escape();
}
