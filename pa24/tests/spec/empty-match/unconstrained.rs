enum Empty {}
fn infer<T, F: FnOnce(Empty) -> T>(f: F) {}
fn pick<T>() -> T {
    loop {}
}
fn main() {
    infer(|_unused| pick());
}
