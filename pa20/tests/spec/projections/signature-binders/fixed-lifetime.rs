// Fixing a local lifetime to 'static requires more than the trait promises.
trait Token {}
impl Token for i32 {}
trait Offset<Start> {
    fn distance(&self, start: &Start) -> u32;
}
trait Stream {
    type Checkpoint;
}
struct Cursor<'a, T>(&'a T);
struct Saved<A, B>(A, B);
impl<'a, T: Token> Stream for Cursor<'a, T> {
    type Checkpoint = Saved<&'a T, Self>;
}
impl<T: Token + 'static> Offset<<Cursor<'_, T> as Stream>::Checkpoint> for Cursor<'_, T> {
    fn distance(&self, _: &<Cursor<'static, T> as Stream>::Checkpoint) -> u32 {
        7
    }
}
fn main() {}
