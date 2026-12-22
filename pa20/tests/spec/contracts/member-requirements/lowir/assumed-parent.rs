trait Source {
    type Item;
    fn read(self, item: Self::Item)
    where
        Self: Source;
}
trait Reader: Source {}

impl<T> Source for (T,) {
    type Item = T;
    fn read(self, item: Self::Item)
    where
        Self: Source,
    {
        let _stored: T = item;
    }
}

fn main() {}
