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
// The receiver `Res<Cow<'de>, u8>` is a subtype of the impl's
// `Res<Cow<'a>, u8>`, which the mapper's bound on `R` requires.
fn by_value<'de: 'a, 'a, R: Conv<Cow<'a>>>(r: Res<Cow<'de>, u8>) -> Res<R, u8> {
    r.map(ByConv)
}
fn by_local<'de: 'a, 'a, R: Conv<Cow<'a>>>(r: Res<Cow<'de>, u8>) -> Res<R, u8> {
    let f = ByConv;
    r.map(f)
}
fn by_turbofish<'de: 'a, 'a, R: Conv<Cow<'a>>>(r: Res<Cow<'de>, u8>) -> Res<R, u8> {
    r.map::<R, ByConv>(ByConv)
}
fn value(r: Res<Len, u8>) -> u8 {
    match r {
        Res::Ok(l) => l.0,
        Res::Err(e) => e,
    }
}
fn main() {
    let x = 4u8;
    check(value(by_value(Res::Ok(Cow(&x)))) == 5);
    check(value(by_local(Res::Ok(Cow(&x)))) == 5);
    check(value(by_turbofish(Res::Ok(Cow(&x)))) == 5);
    check(value(by_value::<Len>(Res::Err(9))) == 9);
}
