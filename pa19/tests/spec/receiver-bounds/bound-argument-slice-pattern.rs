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
fn first<V: Pick<[u32; 3]>>(value: &V) -> u32 {
    match value.pick() {
        [head, ..] => *head,
    }
}
fn last<V: Pick<[u32; 3]>>(value: V) -> u32 {
    match value.pick() {
        [.., tail] => *tail,
    }
}
fn middle<V: Pick<[u32; 3]>>(values: &[V]) -> u32 {
    match values {
        [value, ..] => match value.pick() {
            [_, middle, ..] => *middle,
        },
        [] => 0,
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
    check(first(&&numbers) == 4);
    check(last(numbers) == 6);
    check(last(&numbers) == 6);
    check(middle(&[&numbers]) == 5);
    check(middle(&[numbers]) == 5);
}
