enum Maybe<T> { Some(T), None }
use Maybe::{Some,None};
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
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
fn apply<T, U, F: Mapper<T, U>>(r: Maybe<T>, f: F) -> Maybe<U> {
    match r {
        Some(t) => Some(f.call(t)),
        None => None,
    }
}
trait Conv<T> {
    fn conv(t: T) -> Self;
}
struct Cow<'a>(&'a u8);
struct Len(u8);
impl<'a> Conv<Cow<'a>> for Len {
    fn conv(c: Cow<'a>) -> Len {
        Len(*c.0 + 1)
    }
}
struct ByConv;
impl<'a, R: Conv<Cow<'a>>> Mapper<Cow<'a>, R> for ByConv {
    fn call(self, c: Cow<'a>) -> R {
        R::conv(c)
    }
}
// The parameter `Res<T, E>` and `Maybe<T>` have known heads with holes
// inside; the argument still subtypes into them.
fn by_method_path<'de: 'a, 'a, R: Conv<Cow<'a>>>(r: Res<Cow<'de>, u8>) -> Res<R, u8> {
    Res::map(r, ByConv)
}
fn by_function<'de: 'a, 'a, R: Conv<Cow<'a>>>(r: Maybe<Cow<'de>>) -> Maybe<R> {
    apply(r, ByConv)
}
fn main() {
    let x = 4u8;
    let first = match by_method_path::<Len>(Res::Ok(Cow(&x))) {
        Res::Ok(l) => l.0,
        Res::Err(e) => e,
    };
    check(first == 5);
    let second = match by_function::<Len>(Some(Cow(&x))) {
        Some(l) => l.0,
        None => 0,
    };
    check(second == 5);
}
