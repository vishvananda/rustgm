fn call<F: for<'a, 'b> Fn(&'a u8, &'b u8) -> &'a u8>(_: F) {}
fn main() {}
