trait Store { type Value: 'static; }
fn require<S: ?Sized + Store>(_: &S) {}
fn use_object<T: 'static>(s: &dyn Store<Value = T>) { require(s); }
fn main() {}
