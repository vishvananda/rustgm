enum Marker<I, O> {
    Empty,
    Value(I, O),
}
struct Adapter<F, I, O>(F, Marker<I, O>);
trait Parse<I, O> {
    fn next(self, i: I) -> O;
    fn adapt(self) -> Adapter<Self, I, O>
    where
        Self: Sized,
    {
        Adapter(self, Marker::Empty)
    }
}
impl<I, O, F: Parse<I, O>> Parse<I, O> for Adapter<F, I, O> {
    fn next(self, i: I) -> O {
        self.0.next(i)
    }
}
struct Byte(u8);
impl<I> Parse<I, u8> for Byte {
    fn next(self, _: I) -> u8 {
        self.0
    }
}
trait Hidden {}
impl Hidden for Byte {}
fn build<I>() -> impl Hidden {
    Byte(42)
}
fn run(i: u16) -> u8 {
    build::<u16>().adapt().next(i)
}
fn main() {
    let _ = 1 / ((run(1) == 42) as u8);
}
