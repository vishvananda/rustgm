fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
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
        self
    }
}
trait Cat<Item: ?Sized> {
    type Output;
    fn cat(parts: &Self) -> Self::Output;
}
impl<T: Copy, V: Pick<[T]>> Cat<T> for [V] {
    type Output = [T; 2];
    fn cat(parts: &Self) -> [T; 2] {
        match parts {
            [first, .., last] => match (<V as Pick<[T]>>::pick(first), <V as Pick<[T]>>::pick(last)) {
                ([a, ..], [.., b]) => [*a, *b],
                _ => loop {},
            },
            _ => loop {},
        }
    }
}
impl<S: Pick<str>> Cat<str> for [S] {
    type Output = u8;
    fn cat(_: &Self) -> u8 {
        0
    }
}
trait Glue {
    fn glue<Item: ?Sized>(&self) -> <Self as Cat<Item>>::Output
    where
        Self: Cat<Item>;
}
impl<V> Glue for [V] {
    fn glue<Item: ?Sized>(&self) -> <Self as Cat<Item>>::Output
    where
        Self: Cat<Item>,
    {
        Cat::cat(self)
    }
}
fn ends(values: &[u32]) -> u32 {
    match values {
        [first, .., last] => *first * 10 + *last,
        _ => 0,
    }
}
fn main() {
    let a: &[u32] = &[1, 2];
    let b: &[u32] = &[3];
    // Two impls leave `Item` and the result pending at the call. `[u32]`
    // is only a hint for it: the result normalizes to `[u32; 2]` and
    // the borrow unsizes at the argument.
    check(ends(&[a, b].glue()) == 13);
    let joined: &[u32] = &[b, a].glue();
    check(ends(joined) == 32);
}
