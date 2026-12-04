enum Never {}
enum Res<T, E> {
    Ok(T),
    Err(E),
}
enum Opt<T> {
    None,
    Some(T),
}
struct P(Never, u8);
// Each arm matches only values of an empty type below the input. The input's
// own type has constructors, so none of these arms is unreachable.
#[deny(unreachable_patterns)]
fn variant(r: Res<Never, u8>) -> u8 {
    match r {
        Res::Err(e) => e,
        Res::Ok(n) => match n {},
    }
}
#[deny(unreachable_patterns)]
fn wildcard(r: Res<Never, u8>) -> u8 {
    match r {
        Res::Err(e) => e,
        _ => 0,
    }
}
#[deny(unreachable_patterns)]
fn tuple(x: (Never, u8)) -> u8 {
    match x {
        (_, 1) => 1,
        _ => 0,
    }
}
#[deny(unreachable_patterns)]
fn field(x: P) -> u8 {
    match x {
        P(_, n) => n,
    }
}
#[deny(unreachable_patterns)]
fn option(x: Opt<Never>) -> u8 {
    match x {
        Opt::None => 0,
        Opt::Some(_) => 1,
    }
}
fn main() {
    let _ = variant(Res::Err(1));
    let _ = wildcard(Res::Err(1));
    let _ = option(Opt::None);
    let _ = tuple;
    let _ = field;
}
