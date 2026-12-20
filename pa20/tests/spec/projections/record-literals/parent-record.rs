trait HasRecord {
    type Record;
}
trait Build: HasRecord {
    fn finish(self) -> Self::Record;
}
struct Source<T>(T);
struct Record<T> {
    item: T,
    extra: u8,
}
impl<T> HasRecord for Source<T> {
    type Record = Record<T>;
}
impl<T> Build for Source<T> {
    fn finish(self) -> Self::Record {
        let rec = Self::Record { item: self.0, extra: 2 };
        rec
    }
}
fn main() {
    let rec = Source(40u8).finish();
    let _ = 1 / ((rec.item + rec.extra == 42) as u8);
}
