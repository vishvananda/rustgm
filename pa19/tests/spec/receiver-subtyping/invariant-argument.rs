enum Res<T, E> {
    Ok(T),
    Err(E),
}
trait Mapper<T, U> {
    fn call(self, t: T) -> U;
}
impl<T, E> Res<T, E> {
    fn map<U, F: Mapper<T, U>>(self, f: F) -> Res<U, E> {
        match self {
            Res::Ok(t) => Res::Ok(f.call(t)),
            Res::Err(e) => Res::Err(e),
        }
    }
}
trait Conv<T> {
    fn conv(t: T) -> Self;
}
struct Cell<'a>(&'a mut &'a u8);
struct ByConv;
impl<'a, R: Conv<Cell<'a>>> Mapper<Cell<'a>, R> for ByConv {
    fn call(self, c: Cell<'a>) -> R {
        R::conv(c)
    }
}
// `Cell` is invariant: `'de: 'a` does not make `Cell<'de>` a `Cell<'a>`.
fn borrow<'de: 'a, 'a, R: Conv<Cell<'a>>>(r: Res<Cell<'de>, u8>) -> Res<R, u8> {
    r.map(ByConv)
}
fn main() {}
