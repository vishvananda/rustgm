fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
enum Flow<B, C> {
    Continue(C),
    Break(B),
}
trait Branch {
    type Output;
    type Rest;
    fn branch(self) -> Flow<Self::Rest, Self::Output>;
}
trait FromRest<R> {
    fn from_rest(r: R) -> Self;
}
trait Convert<T> {
    fn convert(t: T) -> Self;
}
impl<T> Convert<T> for T {
    fn convert(t: T) -> T {
        t
    }
}
enum Never {}
enum Res<T, E> {
    Ok(T),
    Err(E),
}
impl<T, E> Branch for Res<T, E> {
    type Output = T;
    type Rest = Res<Never, E>;
    fn branch(self) -> Flow<Res<Never, E>, T> {
        match self {
            Res::Ok(v) => Flow::Continue(v),
            Res::Err(e) => Flow::Break(Res::Err(e)),
        }
    }
}
impl<T, E, F: Convert<E>> FromRest<Res<Never, E>> for Res<T, F> {
    fn from_rest(r: Res<Never, E>) -> Self {
        match r {
            Res::Err(e) => Res::Err(F::convert(e)),
            Res::Ok(n) => match n {},
        }
    }
}
trait Error {
    fn custom() -> Self;
}
trait MapAccess {
    type Error: Error;
}
fn missing<V, E: Error>() -> Res<V, E> {
    Res::Err(E::custom())
}
fn present<V, E>(v: V) -> Res<V, E> {
    Res::Ok(v)
}
// `missing()` leaves `V` and `E` open. Its branch output and residual are
// projections of `Res<?V, ?E>` that meet other applications to the same
// inputs before the residual conversion fixes `?E` to `A::Error`.
fn visit_missing<A: MapAccess>() -> Res<u8, A::Error> {
    let v = match Branch::branch(missing()) {
        Flow::Continue(v) => v,
        Flow::Break(r) => return FromRest::from_rest(r),
    };
    Res::Ok(v)
}
fn visit_present<A: MapAccess>() -> Res<u8, A::Error> {
    let v = match Branch::branch(present(3)) {
        Flow::Continue(v) => v,
        Flow::Break(r) => return FromRest::from_rest(r),
    };
    Res::Ok(v + 1)
}
struct Problem(u8);
impl Error for Problem {
    fn custom() -> Self {
        Problem(7)
    }
}
struct Map;
impl MapAccess for Map {
    type Error = Problem;
}
fn code(r: Res<u8, Problem>) -> u8 {
    match r {
        Res::Ok(v) => v,
        Res::Err(p) => p.0 + 10,
    }
}
fn main() {
    check(code(visit_missing::<Map>()) == 17);
    check(code(visit_present::<Map>()) == 4);
}
