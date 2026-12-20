trait View<I> {
    type Tag;
    fn get(self, value: I) -> I;
}

enum Holder<T> {
    Empty,
    Value(T),
}

impl<I, T> View<I> for Holder<T> {
    type Tag = u16;
    fn get(self, value: I) -> I {
        value
    }
}

fn make<I, T>() -> impl View<I, Tag = u16> {
    Holder::<T>::Empty
}

fn read<V: View<u8, Tag = u16>>(view: V) -> u8 {
    view.get(42)
}

fn main() {
    if read(make()) != 42 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
