enum Slot<T> {
    Value(T),
    Empty,
}
struct Fill<T, const N: usize>(T);
impl<T, const N: usize> Fill<T, N> {
    const ITEM: Slot<T> = Slot::Empty;
    const ARRAY: [Slot<T>; N] = [Self::ITEM; N];
}

struct Buffer<T, const N: usize> {
    entries: [Slot<T>; N],
}
impl<T, const N: usize> Buffer<T, N> {
    const fn blank() -> Self {
        Buffer { entries: Fill::ARRAY }
    }
}

fn main() {
    let data: Buffer<u8, 5> = Buffer::blank();
    let _ = 1 / (match data.entries[4] { Slot::Empty => true, _ => false } as u32);
}
