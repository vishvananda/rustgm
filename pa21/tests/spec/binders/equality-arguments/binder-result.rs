trait Apply<A> {
    type Out;
}
fn rate<T, F, X>(_value: &T, _f: &F)
where
    F: for<'a> Apply<&'a T, Out = X>,
{
}
// The caller's result names `'a`, so no single `X` matches every `'a`.
fn rate_borrowed<T, F>(value: &T, f: &F)
where
    F: for<'a> Apply<&'a T, Out = &'a u8>,
{
    rate(value, f)
}
fn main() {}
