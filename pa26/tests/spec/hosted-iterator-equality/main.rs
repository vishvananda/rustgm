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

fn width(s: &str) -> usize {
    s.chars()
        .rfold((0, false), |(sum, skip), ch| -> (usize, bool) {
            let add: i8 = if skip { 0 } else { 1 };
            (sum.wrapping_add_signed(isize::from(add)), ch == 'x')
        })
        .0
}

fn main() {
    assert_eq!(width("axb"), 2);
    let left = vec![1u8, 2].into_iter();
    let right = [3u8, 4].into_iter();
    assert_eq!(left.pair(right), Some((1, 3)));
}
