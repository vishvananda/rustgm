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
    let a: &[u16] = &[1, 2];
    let b: &[u16] = &[3];
    let _ = ends(&[a, b].glue());
}
