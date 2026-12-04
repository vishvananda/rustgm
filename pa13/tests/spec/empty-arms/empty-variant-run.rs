fn check(ok: bool) {
    if !ok {
        let _ = failure(0);
    }
}
fn failure(x: i32) -> i32 {
    1 / x
}
enum Never {}
enum Res<T, E> {
    Ok(T),
    Err(E),
}
fn unwrap_err(r: Res<Never, u8>) -> u8 {
    match r {
        Res::Ok(n) => match n {},
        Res::Err(e) => e,
    }
}
fn either(r: Res<Never, u8>) -> u8 {
    match r {
        Res::Err(e) => e + 1,
        _ => 0,
    }
}
fn main() {
    check(unwrap_err(Res::Err(4)) == 4);
    check(either(Res::Err(4)) == 5);
}
