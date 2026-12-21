fn inspect(_: for<'a, 'b: 'a> fn(&'a u8, &'b u8) -> &'a u8) {}
fn main() {}
