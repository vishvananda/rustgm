struct Wrap<T>(T);
fn probe<T>(w: &[Wrap<T>]) -> usize {
    match w {
        [] => 0,
        _ => 1,
    }
}
fn main() {}
