trait Store { type Value: Copy; }
fn duplicate<S: ?Sized + Store>(v: &S::Value) -> S::Value { *v }
fn use_object<T: Copy>(v: &T) -> T { duplicate::<dyn Store<Value = T>>(v) }
fn main() {}
