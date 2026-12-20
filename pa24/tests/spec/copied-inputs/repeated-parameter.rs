trait Element: Copy {
    fn check(self);
}
impl Element for u8 {
    fn check(self) {
        let _ = 1 / ((self == 42) as u8);
    }
}
fn twice<F: Fn()>(f: F) {
    f();
    f();
}
fn run<T: Element>(item: T) {
    twice(move || item.check());
}
fn main() {
    run::<u8>(42);
}
