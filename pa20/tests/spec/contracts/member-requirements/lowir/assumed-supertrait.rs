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
    where
        Self: Reader,
    {
        let _stored: T = item;
    }
}

fn main() {}
