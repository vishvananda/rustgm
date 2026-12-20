enum Slot<T> {
    Empty,
    Full(T),
}

impl<T> Slot<T> {
    fn put(&mut self, value: T) {
        *self = Slot::Full(value);
    }
}

trait Select<'a> {
    type Out;
    fn select(self, view: &'a [u8]) -> Self::Out;
}

impl<'a> Select<'a> for u8 {
    type Out = &'a [u8];

    fn select(self, view: &'a [u8]) -> &'a [u8] {
        view
    }
}

fn select<'a, T: Select<'a>>(choice: T, view: &'a [u8]) -> T::Out {
    choice.select(view)
}

fn main() {
    let saved;
    {
        let bytes = [3u8, 7];
        let slice: &[u8] = &bytes;
        let mut result = Slot::Empty;
        let mut store = |choice: u8| result.put(select(choice, slice));
        store(1u8);
        saved = result;
    }
    let value = match saved {
        Slot::Full(view) => view[1],
        Slot::Empty => 0,
    };
    let _ = 1 / ((value == 7) as u32);
}
