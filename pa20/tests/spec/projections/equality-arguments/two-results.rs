trait Measure {
    type Unit;
}
fn pair<A, B, U>(_a: &A, _b: &B)
where
    A: Measure<Unit = U>,
    B: Measure<Unit = U>,
{
}
// One argument cannot be both of the caller's distinct results.
fn forward<A, B, P, Q>(a: &A, b: &B)
where
    A: Measure<Unit = P>,
    B: Measure<Unit = Q>,
{
    pair(a, b)
}
fn main() {}
