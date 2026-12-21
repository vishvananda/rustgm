trait View<'a, 'b> {}
fn check<T>() where for<'a, 'b> T: View<'a, 'b> {}
fn main() {}
