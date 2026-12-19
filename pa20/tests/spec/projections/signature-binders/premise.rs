// An outer lifetime premise is independent of the method-local slot.
trait Enabled<'a> {}
trait Stream {
    type Mark;
}
struct Cursor<'a, 'b, T>(&'a T, &'b T);
impl<'a, 'b, T: Enabled<'a>> Stream for Cursor<'a, 'b, T> {
    type Mark = Self;
}
trait Use<A> {
    fn take(start: A);
}
impl<'a, 'b, T: Enabled<'a>> Use<Self> for Cursor<'a, 'b, T> {
    fn take(_: <Cursor<'a, '_, T> as Stream>::Mark) {}
}
fn main() {}
