trait Access {}
trait Parent: Access {}
trait Erased: Parent {}

impl<A: ?Sized + Access> Access for &mut A {}
impl Access for &mut dyn Erased {}

fn main() {}
