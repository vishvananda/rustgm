// A method-local lifetime can be more general than the impl's trait input.
trait Offset<Start> {
    fn distance(&self, start: &Start) -> u32;
}
trait Stream {
    type Checkpoint;
}
struct Cursor<'a, T>(&'a T);
struct Saved<A, B>(A, B);
impl<'a, T> Stream for Cursor<'a, T> {
    type Checkpoint = Saved<&'a T, Self>;
}
impl<T> Offset<<Cursor<'_, T> as Stream>::Checkpoint> for Cursor<'_, T> {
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
