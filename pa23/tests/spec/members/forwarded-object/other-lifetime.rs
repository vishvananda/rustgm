trait Sealed {}
trait Erased<'a>: Sealed {}
impl<'a, T: ?Sized + Erased<'a>> Erased<'a> for &mut T {}
impl<'a, T: ?Sized + Erased<'a>> Sealed for &mut T {}
fn require<T: Erased<'static>>(_: T) {}
fn pass<'a>(s: &mut dyn Erased<'a>) {
    require(s)
}
fn main() {}
