trait Allowed {}
trait Flow {
    type Value: Allowed;
}
struct Transform<I, F>(I, F);
impl<I: Flow, F: FnOnce(I::Value) -> R, R: Allowed> Flow for Transform<I, F> {
    type Value = F::Output;
}
fn main() {}
