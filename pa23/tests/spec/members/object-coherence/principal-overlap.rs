trait Access {}
impl<A: ?Sized + Access> Access for &mut A {}
impl Access for &mut dyn Access {}

fn main() {}
