enum Never {}
// The input's own type is empty, so its wildcard arm is unreachable.
#[deny(unreachable_patterns)]
fn f(x: Never) -> u8 {
    match x {
        _ => 0,
    }
}
fn main() {
    let _ = f;
}
