fn make<I>(mut n: u8) -> impl FnMut(I) -> (I, u8) {
    move |x| {
        n += 1;
        (x, n)
    }
}
fn main() {
    let (x, y) = make(1)(40u8);
    if x + y != 42 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
