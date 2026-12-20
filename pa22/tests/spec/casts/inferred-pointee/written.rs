fn nonzero<T>(p: *const T) -> bool {
    p as usize != 0
}
fn inspect(value: &u32) -> bool {
    let p = value as *const u32;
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
