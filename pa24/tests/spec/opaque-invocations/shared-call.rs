fn make<I>(mut n: u8) -> impl FnMut(I) -> (I, u8) {
    move |x| {
        n += 1;
        (x, n)
    }
}
fn main() {
    let f = make(1);
    let _ = f(40u8);
}
