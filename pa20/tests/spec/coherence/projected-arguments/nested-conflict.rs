trait Stream {
    type Part;
}
struct Row;
struct Other;
impl Stream for Row {
    type Part = u8;
}
struct Bag<T>(T);
trait Emit<P> {
    fn tag(&self, part: P) -> u8;
}
impl<T: Stream> Emit<(T::Part, u8)> for Bag<T> {
    fn tag(&self, _: (T::Part, u8)) -> u8 {
        1
    }
}
impl Emit<(u8, u8)> for Bag<Row> {
    fn tag(&self, _: (u8, u8)) -> u8 {
        2
    }
}
fn main() {
    let n = Bag(Row).tag((3u8, 1u8));
    let _ = 1 / ((n == 1) as u8);
}
