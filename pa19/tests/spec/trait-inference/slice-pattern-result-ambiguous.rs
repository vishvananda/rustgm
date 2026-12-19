trait Pick<T> {
    fn pick(&self) -> &T;
}
impl<T> Pick<T> for T {
    fn pick(&self) -> &T {
        self
    }
}
impl<T> Pick<T> for &T {
    fn pick(&self) -> &T {
        *self
    }
}
fn first(value: &&[u32; 3]) -> u32 {
    match value.pick() {
        [head, ..] => *head,
    }
}
fn main() {}
