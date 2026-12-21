trait Store { type Value: Copy; }
struct Token;
fn duplicate<S: ?Sized + Store>(v: &S::Value) -> S::Value { *v }
fn main() { let saved = duplicate::<dyn Store<Value = Token>>(&Token); }
