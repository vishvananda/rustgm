fn make<I>(n: u8) -> impl Fn(I, I) -> (I, u8) {
    move |x, _| (x, n)
}
fn main() {
    let (x, y) = make(2)(40u8, 40u16);
}
