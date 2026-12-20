enum Slot<T> {
    Empty,
    Full(T),
}

fn put<'a>(source: &'a u8, output: &mut Slot<&'a u8>) {
    *output = Slot::Full(source);
}

fn main() {
    let saved;
    {
        let bytes = [3u8, 7];
        let mut result = Slot::Empty;
        let mut store = |index: usize| put(&bytes[index], &mut result);
        store(0);
        store(1);
        saved = result;
    }
    let value = match saved {
        Slot::Full(view) => *view,
        Slot::Empty => 0,
    };
    let _ = 1 / ((value == 7) as u32);
}
