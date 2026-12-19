trait Measure {
    type Unit;
}
trait Total {}
fn record<M, U>(_value: &M)
where
    M: Measure<Unit = U>,
    U: Total,
{
}
// The equality makes `U` the caller's own `U`, which is not known to be
// `Total`.
fn forward<M, U>(value: &M)
where
    M: Measure<Unit = U>,
{
    record(value)
}
fn main() {}
