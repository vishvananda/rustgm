trait Part<Parent: ?Sized>: Copy {}
trait Record { type Field: Part<Self>; }
impl<T: Record> Part<T> for T::Field {}
impl<T: Copy> Record for T { type Field = T; }
fn main() {}
