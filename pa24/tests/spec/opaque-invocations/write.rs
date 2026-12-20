fn identity<I>() -> impl Fn(I) -> I {
    |x| x
}
fn main() {
    let mut n = 42u8;
    let p = identity()(&n);
    n = 0;
    if *p == 0 {
        let _ = fail(0);
    }
}
fn fail(n: u8) -> u8 {
    1 / n
}
