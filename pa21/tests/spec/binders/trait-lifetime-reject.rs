trait View<'a, 'b> {}
fn check<T>() where T: for<'a, 'b: 'a> View<'a, 'b> {}
fn main() {}
