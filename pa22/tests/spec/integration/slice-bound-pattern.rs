trait Pick<T: ?Sized> {
    fn pick(&self) -> &T;
}
impl<T: ?Sized> Pick<T> for T {
    fn pick(&self) -> &T {
        self
    }
}
impl<T: ?Sized> Pick<T> for &T {
    fn pick(&self) -> &T {
        *self
    }
}
fn first<T: Copy, V: Pick<[T]>>(values: &[V], fallback: T) -> T {
    match values {
        [value, ..] => match value.pick() {
            [head, ..] => *head,
            [] => fallback,
        },
        [] => fallback,
    }
}
fn only<V: Pick<[u32]>>(value: &V) -> u32 {
    match value.pick() {
        [single] => *single,
        _ => 0,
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
    let a: &[u32] = &[7];
    let b: &[u32] = &[2, 3];
    let empty: &[u32] = &[];
    check(first(&[a, b], 0) == 7);
    check(first(&[b, a], 0) == 2);
    check(first(&[empty], 9) == 9);
    check(only(&a) == 7);
    check(only(&b) == 0);
}
