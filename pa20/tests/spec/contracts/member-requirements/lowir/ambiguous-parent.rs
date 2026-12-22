trait Source<I> {
    type Item;
    fn read(self, item: Self::Item)
    where
        Self: Reader;
}
trait Reader: Source<u8> {}

fn main() {}
