use std::{marker::PhantomData, sync::Arc};
trait Scalar: Copy + Send + Sync + 'static {}
impl Scalar for u32 {}
trait Evaluate<T: Scalar>: Send + Sync {
    fn apply(&self, n: T) -> T;
}
struct Id<T> {
    value: u8,
    marker: PhantomData<T>,
}
impl<T: Scalar> Id<T> {
    fn new(value: u8) -> Self {
        Self {
            value,
            marker: PhantomData,
        }
    }
}
impl<T: Scalar> Evaluate<T> for Id<T> {
    fn apply(&self, n: T) -> T {
        let _ = self.value;
        n
    }
}
fn make<T: Scalar>(selector: bool) -> Arc<dyn Evaluate<T>> {
    let (n, op) = match selector {
        true => (0, Arc::new(Id::new(0)) as Arc<dyn Evaluate<T>>),
        false => (1, Arc::new(Id::new(1)) as Arc<dyn Evaluate<T>>),
    };
    let _: u32 = n;
    op
}
fn main() {
    let op = make::<u32>(false);
    println!("{}", op.apply(42u32));
}
