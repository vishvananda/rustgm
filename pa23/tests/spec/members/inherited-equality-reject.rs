trait Same { type Output; }
impl<T> Same for T { type Output = T; }
trait Parent { type Right; }
trait Combine: Parent { type Left: Same<Output = Self::Right>; }
fn require<C: ?Sized + Combine>(_: &C) {}
fn use_object(s: &dyn Combine<Left = u8, Right = i32>) { require(s); }
fn main() {}
