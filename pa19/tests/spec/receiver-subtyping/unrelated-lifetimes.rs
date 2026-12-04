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
struct Cow<'a>(&'a u8);
struct ByConv;
impl<'a, R: Conv<Cow<'a>>> Mapper<Cow<'a>, R> for ByConv {
    fn call(self, c: Cow<'a>) -> R {
        R::conv(c)
    }
}
// Without `'de: 'a`, `Cow<'de>` is not a subtype of `Cow<'a>`.
fn borrow<'de, 'a, R: Conv<Cow<'a>>>(r: Res<Cow<'de>, u8>) -> Res<R, u8> {
    r.map(ByConv)
}
fn main() {}
