fn make<I>(n: u8) -> impl FnOnce(I) -> (I, u8) {
    move |x| (x, n)
}
fn main() {
    let (x, y) = make(2)(40u8);
    if x + y != 42 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
