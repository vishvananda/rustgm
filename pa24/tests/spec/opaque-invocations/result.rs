enum Maybe<E> {
    Empty,
    Value(E),
}
fn pair<I, E>(value: u8) -> impl Fn(I) -> (I, u8, Maybe<E>) {
    move |x| (x, value, Maybe::Empty)
}
fn main() {
    let (i, n, item): (u8, u8, Maybe<u16>) = pair(2)(40u8);
    match item {
        Maybe::Empty if i + n == 42 => {}
        _ => {
            let _ = fail(0);
        }
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
