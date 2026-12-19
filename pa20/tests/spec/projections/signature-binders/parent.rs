// A projected supertrait argument uses the same generic checkpoint.
trait Token {}
impl Token for i32 {}
trait Offset<Start> {
    fn distance(&self, start: &Start) -> u32;
}
trait Stream: Offset<<Self as Stream>::Checkpoint> {
    type Checkpoint;
}
struct Cursor<'a, T>(&'a T);
struct Saved<A, B>(A, B);
impl<'a, T: Token> Stream for Cursor<'a, T> {
    type Checkpoint = Saved<&'a T, Self>;
}
impl<T: Token> Offset<<Cursor<'_, T> as Stream>::Checkpoint> for Cursor<'_, T> {
    fn distance(&self, _: &<Cursor<'_, T> as Stream>::Checkpoint) -> u32 {
        7
    }
}
fn main() {
    let value = 2i32;
    let now = Cursor(&value);
    let start = Saved(&value, Cursor(&value));
    let _ = 1 / ((now.distance(&start) == 7) as u8);
}
