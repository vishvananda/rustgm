trait Score {}
trait Apply<A> {
    type Out;
}
fn rate<T, F, X>(_value: &T, _f: &F)
where
    F: for<'a> Apply<&'a T, Out = X>,
    X: Score,
{
}
// The equality makes `X` the caller's own `X`, which is not known to be
// `Score`.
fn rate_any<T, F, X>(value: &T, f: &F)
where
    F: for<'a> Apply<&'a T, Out = X>,
{
    rate(value, f)
}
fn main() {}
