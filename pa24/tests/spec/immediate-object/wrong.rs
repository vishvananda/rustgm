trait Score<T> {
    fn points(&self) -> usize;
}
struct Fixed;
impl<T> Score<T> for Fixed {
    fn points(&self) -> usize {
        40
    }
}
struct Outer<'a, T> {
    data: &'a [T],
    metric: &'a dyn Score<T>,
}
impl<T> Score<T> for Outer<'_, T> {
    fn points(&self) -> usize {
        (|this: &Outer<u16>| this.data.len() + this.metric.points())(self)
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let v = Outer {
        data: &[0u32, 1u32],
        metric: &Fixed,
    };
    if v.points() != 42 {
        let _ = fail(0);
    }
}
