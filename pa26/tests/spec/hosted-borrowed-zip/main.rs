fn slots<T: Default>() -> [T; 2] {
    [T::default(), T::default()]
}

fn pair<T: Copy>(slot: &T, value: T) -> (T, T) {
    (*slot, value)
}

fn inspect<T: Copy + Default, I: IntoIterator<Item = T>>(source: I) -> ([T; 2], Vec<(T, T)>) {
    let mut values = source.into_iter();
    let mut out = slots();
    let mut seen = Vec::new();
    out.iter_mut().zip(&mut values).for_each(|(dst, value)| {
        // The item supplies &mut T. Calling pair takes a shared reborrow.
        seen.push(pair(dst, value));
    });
    (out, seen)
}

fn main() {
    let (out, seen) = inspect([3u8, 4, 5]);
    assert_eq!(out, [0, 0]);
    assert_eq!(seen, [(0, 3), (0, 4)]);
}
