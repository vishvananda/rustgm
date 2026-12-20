trait Scalar: Copy {}
impl Scalar for u32 {}
impl Scalar for u8 {}
trait Evaluate<T: Scalar> {
    fn apply(&self, n: T) -> T;
}
struct Id<T: Scalar> {
    op: fn(T) -> T,
}
fn same<T: Scalar>(n: T) -> T {
    n
}
impl<T: Scalar> Id<T> {
    fn new() -> Self {
        Self { op: same::<T> }
    }
}
impl<T: Scalar> Evaluate<T> for Id<T> {
    fn apply(&self, n: T) -> T {
        (self.op)(n)
    }
}
fn run<T: Scalar>(n: T) -> T {
    let id = Id::<u8>::new();
    let object = &id as &dyn Evaluate<T>;
    object.apply(n)
}
fn main() {
    let n = run(42u32);
    if n != 42 {
        let _ = fail(0);
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
