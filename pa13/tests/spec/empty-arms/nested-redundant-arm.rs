enum Never {}
enum Res<T, E> {
    Ok(T),
    Err(E),
}
// `Res::Ok(_)` stays reachable, but the final wildcard repeats both arms.
#[deny(unreachable_patterns)]
fn f(r: Res<Never, u8>) -> u8 {
    match r {
        Res::Err(e) => e,
        Res::Ok(_) => 0,
        _ => 1,
    }
}
fn main() {
    let _ = f(Res::Err(1));
}
