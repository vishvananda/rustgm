struct Row {
    n: u8,
}
trait Pair {
    type Item;
    fn make(a: Self::Item, b: Self::Item) -> Self;
}
impl<T> Pair for (T, T) {
    type Item = T;
    fn make(a: T, b: T) -> Self {
        (a, b)
    }
}
impl<T> Pair for (T,) {
    type Item = T;
    fn make(a: T, _b: T) -> Self {
        (a,)
    }
}
trait Collect: Iterator + Sized {
    fn collect_two<P>(mut self) -> Option<P>
    where
        Self: Iterator<Item = P::Item>,
        P: Pair,
    {
        Some(P::make(self.next()?, self.next()?))
    }
}
impl<I: Iterator> Collect for I {}
fn compare(items: &[Row]) -> bool {
    items
        .iter()
        .collect_two()
        .into_iter()
        .zip(items.iter())
        .any(|((a, b), item)| (*a).n < (*b).n && item.n == 3)
}
fn main() {
    println!("{}", compare(&[Row { n: 3 }, Row { n: 8 }]));
    #[cfg(wrong)]
    let _ = [1, 2]
        .iter()
        .collect_two()
        .zip(Some(3))
        .is_some_and(|((a, b, c), _)| {
            let _: (&i32, &i32, &i32) = (a, b, c);
            true
        });
}
