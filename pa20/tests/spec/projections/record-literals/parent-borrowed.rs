trait HasRecord {
    type Record;
}
trait Build: HasRecord {
    fn finish(self) -> Self::Record;
}
struct Source<'a>(&'a u8);
struct Record<'a> {
    item: &'a u8,
}
impl<'a> HasRecord for Source<'a> {
    type Record = Record<'a>;
}
impl<'a> Build for Source<'a> {
    fn finish(self) -> Self::Record {
        Self::Record { item: self.0 }
    }
}
fn main() {
    let value = 42;
    let rec = Source(&value).finish();
    let _ = 1 / ((*rec.item == 42) as u8);
}
