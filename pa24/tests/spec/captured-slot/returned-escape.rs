enum Slot<T> {
    Empty,
    Full(T),
}

impl<T> Slot<T> {
    fn put(&mut self, value: T) {
        *self = Slot::Full(value);
    }
}

fn identity(view: &[u8]) -> &[u8] {
    view
}

fn main() {
    let saved;
    {
        let bytes = [3u8, 7];
        let slice: &[u8] = &bytes;
        let mut result = Slot::Empty;
        let mut store = || result.put(identity(slice));
        store();
        saved = result;
    }
    let value = match saved {
        Slot::Full(view) => view[1],
        Slot::Empty => 0,
    };
    let _ = 1 / ((value == 7) as u32);
}
