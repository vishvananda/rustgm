trait Store { type Value: 'static; }
fn require<S: ?Sized + Store>(_: &S) {}
fn use_object<'a: 'static>(s: &dyn Store<Value = &'a u8>) { require(s); }
fn main() {}
