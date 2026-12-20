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
    fn pair<P: Pair<Item = Self::Item>>(mut self) -> Option<P> {
        Some(P::make(self.next()?, self.next()?))
    }
    fn collect_two<P>(mut self) -> Option<P>
    where
        Self: Iterator<Item = P::Item>,
        P: Pair,
    {
        Some(P::make(self.next()?, self.next()?))
    }
}

impl<I: Iterator> Collect for I {}
fn compare(items: &[&Row]) -> bool {
    items.iter().collect_two().is_some_and(|(a, b)| a.n < b.n)
}
fn sum(items: &[Row]) -> u8 {
    match items.iter().collect_two() {
        Some((a, b)) => a.n + b.n,
        None => 0,
    }
}
fn main() {
    let rows = [Row { n: 3 }, Row { n: 8 }];
    assert!(compare(&[&rows[0], &rows[1]]));
    assert!(!compare(&[&rows[0]]));
    assert!(rows.iter().pair().is_some_and(|(a, b)| a.n < b.n));
    println!("{}", sum(&rows));
    #[cfg(wrong)]
    let _: Option<(u8, u8)> = rows.iter().collect_two();
}
