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

struct Mapped<T, F>(T, F);
impl<T, F: FnOnce(T) -> B, B> Values for Mapped<T, F> {
    type Item = B;
    fn first(self) -> B {
        (self.1)(self.0)
    }
}
impl<T> Row<T> {
    fn map<B, F: FnOnce(T) -> B>(self, run: F) -> Mapped<T, F> {
        Mapped(self.0, run)
    }
}
struct FlatMap<T, F>(T, F);
impl<T, F: FnOnce(T) -> B, B: Values> Values for FlatMap<T, F> {
    type Item = B::Item;
    fn first(self) -> Self::Item {
        (self.1)(self.0).first()
    }
}
impl<T> Row<T> {
    fn flatten<B: Values, F: FnOnce(T) -> B>(self, run: F) -> FlatMap<T, F> {
        FlatMap(self.0, run)
    }
}
fn consume<T>(source: impl Values<Item = T>, run: impl FnOnce(T) -> u8) -> u8 {
    run(source.first())
}

fn main() {
    let entry = Entry { key: 23 };
    let val = consume(
        Row(1u8).flatten(|n| Row(n).map(|v| (entry, v as u16))),
        |(item, n)| item.key + n,
    );
    let _ = 1 / ((val == 24) as u8);
}
