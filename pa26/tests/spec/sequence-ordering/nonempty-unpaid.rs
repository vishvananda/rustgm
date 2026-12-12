fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct N;
fn main() {
    let a: [N; 1] = [N];
    let b: [N; 1] = [N];
    let _ = a < b;
}
