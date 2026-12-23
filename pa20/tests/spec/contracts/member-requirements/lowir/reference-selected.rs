trait Source {
    type Item;
    fn read(self, item: Self::Item)
    where
        Self: Reader;
}
trait Reader: Source {}

impl<'a> Source for &'a u8 {
    type Item = &'a u8;
    fn read(self, item: &'a u8)
    where
        Self: Reader,
    {
    }
}

fn main() {}
