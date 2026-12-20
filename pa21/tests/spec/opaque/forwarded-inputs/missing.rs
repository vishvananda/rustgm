trait Construct {
    fn construct() -> Self;
}
impl Construct for u8 {
    fn construct() -> Self {
        42
    }
}
trait Produce<T> {
    fn make(self) -> T;
}
struct Number<T>(T);
impl<T> Produce<T> for Number<T> {
    fn make(self) -> T {
        self.0
    }
}
trait Extra {}
impl Extra for u8 {}
fn supplied<T: Construct + Extra>() -> impl Produce<T> {
    Number(T::construct())
}
fn forwarded<T: Construct>() -> impl Produce<T> {
    supplied()
}
fn main() {
    let _ = 1 / ((forwarded::<u8>().make() == 42) as u8);
}
