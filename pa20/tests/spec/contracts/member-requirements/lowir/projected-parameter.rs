trait Source {
    type Item;
    fn read(self, item: Self::Item) -> Self::Item
    where
        Self: Reader;
}
trait Reader: Source {}

impl<T> Source for (T,) {
    type Item = T;
    fn read(self, item: <(T,) as Source>::Item) -> Self::Item
    where
        (T,): Reader,
    {
        let checked: Self::Item = item;
        checked
    }
}
impl<T> Reader for (T,) {}

fn main() {
    let n = (3u8,).read(7);
    let _ = 1 / ((n == 7) as u8);
}
