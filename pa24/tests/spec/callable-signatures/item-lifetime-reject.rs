fn same<'a, T: 'a>(x: &'a T) -> &'a T { x }
fn call<A, B, F: FnOnce(A) -> B>(f: F, x: A) -> B { f(x) }
fn save() -> &'static u8 { let local = 8u8; call(same, &local) }
fn main() {}
