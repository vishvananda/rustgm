#[inline(never)]
pub fn element<T>(s: &[T], index: usize) -> &T {
    &s[index]
}

#[inline]
pub fn step<T>(s: &[T], index: usize) -> &T {
    element(s, index)
}

#[inline]
pub fn forward<T>(s: &[T], index: usize) -> &T {
    step(s, index)
}

#[inline(never)]
pub fn boundary<T>(s: &[T], index: usize) -> &T {
    step(s, index)
}

#[inline(never)]
fn first<T>(left: T, _right: T) -> T {
    left
}

#[inline]
pub fn reversed<T>(left: T, right: T) -> T {
    first(right, left)
}

#[inline]
pub fn counted<'a, T>(values: &'a [T], index: usize, calls: &mut usize) -> &'a T {
    *calls += 1;
    forward(values, index)
}
