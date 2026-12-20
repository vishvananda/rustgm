trait HasRecord {
    type Record;
}
trait Build: HasRecord {
    fn finish(self) -> Self::Record;
}
struct Source;
struct Record<T> {
    item: T,
}
impl HasRecord for Source {
    type Record = Record<u8>;
}
impl Build for Source {
    fn finish(self) -> Self::Record {
        Self::Record { item: false }
    }
}
fn main() {}
