trait Store { type Value: Copy; }
fn require<S: ?Sized + Store>(_: &S) {}
fn use_object<T: Copy>(s: &dyn Store<Value = T>) { require(s); }
fn main() {}
