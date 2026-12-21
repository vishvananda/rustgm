trait View<'a, 'b> {}
fn check<T>() where T: for<'a, 'b> View<'a, 'b> {}
fn main() {}
