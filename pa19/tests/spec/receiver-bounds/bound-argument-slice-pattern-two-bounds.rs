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
fn first<V: Pick<[u32; 3]> + Pick<[u32; 2]>>(value: &V) -> u32 {
    match value.pick() {
        [head, ..] => *head,
    }
}
fn main() {}
