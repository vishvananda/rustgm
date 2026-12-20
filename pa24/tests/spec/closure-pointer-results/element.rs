fn nonzero<T>(p: *const T) -> bool {
    p as usize != 0
}
fn apply<T, F: FnOnce(&[u32; 2]) -> *const T>(value: &u32, f: F) -> *const T {
    f(&[1, 2])
}
fn inspect(value: &u32) -> bool {
    let p: *const u32 = apply(value, |r| r as *const _);
    nonzero(p)
}
fn main() {
    if !inspect(&42u32) {
        let _ = fail(0);
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
