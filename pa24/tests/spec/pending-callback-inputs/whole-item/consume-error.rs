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

fn consume<T>(source: impl Values<Item = T>, run: impl FnOnce(T) -> u8) -> u8 {
    run(source.first())
}

fn main() {
    let entry = Entry { key: 23 };
    let val = consume(Row((entry, true)), |(item, n)| item.key + n);
    let _ = 1 / ((val == 24) as u8);
}
