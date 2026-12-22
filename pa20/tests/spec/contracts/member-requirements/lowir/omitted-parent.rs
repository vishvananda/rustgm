trait Source {
    type Item;
    fn read(self, item: Self::Item)
    where
        Self: Reader;
}
trait Reader: Source {}

impl<T> Source for (T,) {
    type Item = T;
    fn read(self, item: Self::Item)
    {
        let _stored: T = item;
    }
}
impl<T> Reader for (T,) {}

fn main() {
    (3u8,).read(7);
}
