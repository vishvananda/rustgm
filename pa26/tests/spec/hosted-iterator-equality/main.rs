trait Pair: Iterator {
    fn pair<I: Iterator<Item = Self::Item>>(self, other: I) -> Option<(Self::Item, Self::Item)>;
}

impl<T> Pair for std::vec::IntoIter<T>
where
    Self: Iterator<Item = T>,
{
    fn pair<I: Iterator<Item = Self::Item>>(mut self, mut other: I) -> Option<(T, T)> {
        Some((self.next()?, other.next()?))
    }
}

fn main() {
    let left = vec![1u8, 2].into_iter();
    let right = [3u8, 4].into_iter();
    assert_eq!(left.pair(right), Some((1, 3)));
}
