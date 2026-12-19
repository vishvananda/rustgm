trait Access {}
trait Erased {}

impl<A: ?Sized + Access> Access for &mut A {}
impl Access for &mut dyn Erased {}
impl Access for dyn Erased {}

fn main() {}
