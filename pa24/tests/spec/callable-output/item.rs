trait Allowed {}
trait Flow {
    type Value: Allowed;
}
struct Transform<I, F>(I, F);
impl<I: Flow, F: Fn(I::Value) -> R, R: Allowed> Flow for Transform<I, F> {
    type Value = F::Output;
}
struct Start;
impl Flow for Start {
    type Value = u8;
}
impl Allowed for u8 {}
impl Allowed for u16 {}
fn mapped<I: Flow<Value = u16>>(_map: I) -> u8 {
    42
}
fn add(x: u8) -> u16 {
    x as u16 + 1
}
fn main() {
    let _ = 1 / ((mapped(Transform(Start, add)) == 42) as u8);
}
