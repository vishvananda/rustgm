enum Maybe<E> {
    Empty,
    Value(E),
}
fn pair<I, E>(value: u8) -> impl Fn(I) -> (I, u8, Maybe<E>) {
    move |x| (x, value, Maybe::Empty)
}
fn main() {
    let _ = pair(2)(40u8);
}
