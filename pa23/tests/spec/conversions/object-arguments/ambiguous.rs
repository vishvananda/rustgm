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
impl<T: Scalar> Evaluate<u32> for Id<T> {
    fn apply(&self, n: u32) -> u32 {
        n
    }
}
fn run(n: u32) -> u32 {
    let id = Id::new();
    let object = &id as &dyn Evaluate<u32>;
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
