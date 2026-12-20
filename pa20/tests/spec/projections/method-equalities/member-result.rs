trait Feed {
    type Item;
    fn take(self) -> Self::Item;
}
trait Wrap: Sized {
    type Part;
    fn gather<F: Feed<Item = Self::Part>>(input: F) -> F::Item;
}
struct Packet<T>(T);
impl<T> Wrap for Packet<T> {
    type Part = Self;
    fn gather<F: Feed<Item = Self::Part>>(input: F) -> Self {
        input.take()
    }
}
struct One<T>(T);
impl<T> Feed for One<T> {
    type Item = T;
    fn take(self) -> T {
        self.0
    }
}
fn main() {
    let x = Packet::<u8>::gather(One(Packet(42u8)));
    let _ = 1 / ((x.0 == 42) as u8);
}
