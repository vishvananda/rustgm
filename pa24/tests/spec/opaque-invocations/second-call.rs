fn make<I>(n: u8) -> impl FnOnce(I) -> (I, u8) {
    move |x| (x, n)
}
fn main() {
    let f = make(2);
    let _ = f(40u8);
    let _ = f(40u8);
}
