use std::sync::Arc;
trait Score<T>: Send + Sync {
    fn points(&self) -> usize;
}
struct Fixed;
impl<T> Score<T> for Fixed {
    fn points(&self) -> usize {
        40
    }
}
struct Outer<T> {
    data: Box<[T]>,
    metric: Arc<dyn Score<T>>,
}
impl<T: Send + Sync + 'static> Score<T> for Outer<T> {
    fn points(&self) -> usize {
        #[cfg(not(wrong))]
        let answer = (|this: &Outer<_>| this.data.len() + this.metric.points())(self);
        #[cfg(wrong)]
        let answer = (|this: &Outer<u8>| this.data.len() + this.metric.points())(self);
        answer
    }
}
fn main() {
    let v = Outer {
        data: vec![0u32, 1u32].into_boxed_slice(),
        metric: Arc::new(Fixed),
    };
    println!("{}", v.points());
}
