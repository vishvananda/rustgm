trait Part<Parent: ?Sized>: Copy {}
trait Record { type Field: Part<Self>; }
impl<T: Record> Part<T> for T::Field {}
struct Row;
impl Record for Row { type Field = Row; }
fn main() {}
