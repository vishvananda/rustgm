trait Call<A> {
    type Out;
    fn call(&self, input: A) -> Self::Out;
}
fn keep<'b, F, X>(value: &'b u8, f: &F) -> u8
where
    F: Call<&'b u8, Out = X>,
    X: 'static,
{
    let _ = f.call(value);
    0
}
// The inferred argument is the caller's `&'b u8`, which need not be
// `'static`.
fn keep_again<'b, F>(value: &'b u8, f: &F) -> u8
where
    F: Call<&'b u8, Out = &'b u8>,
{
    keep(value, f)
}
fn main() {}
