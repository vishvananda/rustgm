fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
use core::cmp::Ordering;
struct N;
impl PartialEq for N {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl PartialOrd for N {
    fn partial_cmp(&self, _: &Self) -> Option<Ordering> {
        Some(Ordering::Equal)
    }
}
fn main() {
    let a: [N; 0] = [];
    let b: [N; 0] = [];
    check(!(a < b));
}
