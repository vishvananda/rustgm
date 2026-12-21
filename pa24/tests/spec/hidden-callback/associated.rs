struct Task<F>(F);
trait Execute {
    type Value;
    fn execute(self) -> Self::Value;
}
impl<F: FnOnce(bool) -> u32 + Send> Execute for Task<F> {
    type Value = u32;
    fn execute(self) -> Self::Value {
        (self.0)(true)
    }
}
fn wrap<F: FnOnce(u32) -> u32>(f: F) -> impl FnOnce(bool) -> u32 {
    move |ok| f(if ok { 4 } else { 0 })
}
fn apply<T: Execute>(task: T) -> T::Value {
    task.execute()
}
fn run<F: FnOnce(u32) -> u32 + Send>(f: F) -> u32 {
    apply(Task(wrap(f)))
}
fn main() {
    let value = run(|n| n + 3);
    let _ = 1 / ((value == 7) as u32);
}
