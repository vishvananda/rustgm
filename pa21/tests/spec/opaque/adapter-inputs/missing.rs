trait Value<T> {
    fn make(self) -> T;
}
struct Producer<T>(fn() -> T);
impl<T> Value<T> for Producer<T> {
    fn make(self) -> T {
        self.0()
    }
}
trait Build {
    fn build() -> Self;
}
impl Build for u8 {
    fn build() -> Self {
        13
    }
}
fn make<T: Build>() -> Producer<T> {
    Producer(T::build)
}
fn number() -> impl Value<u16> {
    make()
}
fn main() {
    let _ = 1 / ((number().make() == 13) as u8);
}
