trait Transform<T> {
    type Output;
}
trait Source {
    type Element;
}
trait Sink<T> {
    type State: State<T, Value = Self::Value>;
    type Value;
}
trait State<T> {
    type Value;
}

struct Adapt<C, F>(C, F);
struct Step<C, F, R>(C, F, R);

impl<T, U, C, F> Sink<T> for Adapt<C, F>
where
    C: Sink<U::Element>,
    F: Transform<T, Output = U>,
    U: Source,
{
    type State = Step<C, F, C::Value>;
    type Value = C::Value;
}
impl<T, U, C, F> State<T> for Step<C, F, C::Value>
where
    C: Sink<U::Element>,
    F: Transform<T, Output = U>,
    U: Source,
{
    type Value = C::Value;
}
fn main() {}
