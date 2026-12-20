use std::ops::Mul;
struct Step(usize);
impl Mul<Step> for usize {
    type Output = usize;
    fn mul(self, step: Step) -> usize {
        self * step.0 + 1
    }
}
fn positions<T>(_: T, stride: usize) -> (usize, usize) {
    let first = |n| stride * n;
    let second = |n| stride * n;
    (first(3), second(Step(3)))
}
fn main() {
    assert_eq!(positions((), 2), (6, 7));
}
