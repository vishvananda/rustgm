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
fn first(value: &[u32; 3]) -> u32 {
    match value.pick() {
        [head, ..] => *head,
    }
}
fn last<V: Pick<[u32; 3]>>(value: &V) -> u32 {
    match Pick::pick(value) {
        [.., tail] => *tail,
    }
}
fn pair(value: &[u32; 2]) -> u32 {
    match value.pick() {
        [left, right] => *left + *right,
    }
}
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
fn main() {
    let numbers = [4u32, 5, 6];
    check(first(&numbers) == 4);
    check(last(&numbers) == 6);
    check(last(&&numbers) == 6);
    check(pair(&[2, 3]) == 5);
}
