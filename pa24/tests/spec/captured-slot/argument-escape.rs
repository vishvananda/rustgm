enum Slot<T> {
    Empty,
    Full(T),
}

impl<T> Slot<T> {
    fn put(&mut self, value: T) {
        *self = Slot::Full(value);
    }
}

fn main() {
    let saved;
    {
        let bytes = [3u8, 7];
        let slice: &[u8] = &bytes;
        let mut result = Slot::Empty;
        let mut store = |input| result.put(input);
        store(slice);
        saved = result;
    }
    let value = match saved {
        Slot::Full(view) => view[1],
        Slot::Empty => 0,
    };
    let _ = 1 / ((value == 7) as u32);
}
