enum Slot<T> {
    Full(T),
    Empty,
}

type Alias<T> = Slot<T>;

fn main() {
    let _ = Alias::Full::<u8>(1);
    let _ = Slot::<u8>::Empty;
}
