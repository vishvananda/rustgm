trait Values {
    type Item;
    fn first(self) -> Self::Item;
}
struct Entry {
    key: u8,
}
struct Row<T>(T);
impl<T> Values for Row<T> {
    type Item = T;
    fn first(self) -> T {
        self.0
    }
}

fn consume<T, V: Values<Item = T>, F: FnOnce(T) -> u8>(source: V, run: F) -> u8 {
    run(source.first())
}

fn main() {
    let entry = Entry { key: 23 };
    let val = consume(Row((entry, 1u8)), |(item, n)| item.key + n);
    let _ = 1 / ((val == 24) as u8);
}
