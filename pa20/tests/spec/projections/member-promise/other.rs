trait Row {
    type Item;
}
trait Visit {
    fn visit(&self);
}
trait Table<T> {
    type Entry: Row<Item = T>;
    fn read<U>(value: &U)
    where
        <Self::Entry as Row>::Item: Visit,
    {
        value.visit();
    }
}

fn main() {}
