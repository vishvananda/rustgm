use std::sync::Arc;
mod worker {
    pub trait Process<T> {
        fn process(&self, values: &mut [T]);
    }
}
struct Planner<T>(T);
impl<T: Default + 'static> Planner<T> {
    fn new() -> Self {
        Self(T::default())
    }
    fn plan(&mut self) -> Arc<dyn worker::Process<T>> {
        Arc::new(Zero)
    }
}
struct Zero;
impl<T: Default> worker::Process<T> for Zero {
    fn process(&self, values: &mut [T]) {
        values[0] = T::default();
    }
}
fn run<T: Default + 'static>(n: T) -> T {
    let p = Planner::new().plan();
    let mut v = vec![n];
    #[cfg(conflict)]
    p.process(&mut [1u8]);
    #[cfg(shared)]
    p.process(&v);
    p.process(&mut v);
    v.remove(0)
}
fn main() {
    println!("{}", run(6u8));
}
