trait Build<T> {
    fn build(value: T) -> Self;
}
struct Holder<T>(T);
impl<T> Build<T> for Holder<T> {
    fn build(value: T) -> Self {
        Holder(value)
    }
}

fn make() -> Holder<fn(u8) -> u8> {
    Holder::build(|x| x + 1)
}

fn main() {
    let _ = 1 / ((make().0(7) == 8) as u8);
}
