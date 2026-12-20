fn make<I>(n: u8) -> impl Fn(I) -> (I, u8) {
    move |x| (x, n)
}
fn main() {
    let (x, y): (u16, u8) = make(2)(40u8);
}
