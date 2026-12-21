trait View<'a, 'b> {}
fn check<T>() where for<'a, 'b: 'a> T: View<'a, 'b> {}
fn main() {}
