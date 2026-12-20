trait Element: Clone {}
impl Element for u8 {}
trait Row {
    type Item: Element;
    fn check(value: Self::Item);
}
fn twice<F: Fn()>(f: F) {
    f();
    f();
}
fn run<T: Row>(item: T::Item) {
    twice(move || T::check(item));
}
struct Bytes;
impl Row for Bytes {
    type Item = u8;
    fn check(value: u8) {
        let _ = 1 / ((value == 42) as u8);
    }
}
fn main() {
    run::<Bytes>(42);
}
