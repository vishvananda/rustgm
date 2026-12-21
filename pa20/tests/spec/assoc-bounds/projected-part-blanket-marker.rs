trait Marker {}
impl<T: Copy> Marker for T {}
trait Part<Parent: ?Sized>: Marker {}
trait Record { type Field: Part<Self>; }
impl<T: Record> Part<T> for T::Field {}
impl<T: Copy> Record for T { type Field = T; }
fn main() {}
