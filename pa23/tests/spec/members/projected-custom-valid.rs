trait Measure { fn size(&self) -> u8; }
trait Store { type Value: Measure; }
fn size<S: ?Sized + Store>(v: &S::Value) -> u8 { v.size() }
fn use_object<T: Measure>(v: &T) -> u8 { size::<dyn Store<Value = T>>(v) }
fn main() {}
