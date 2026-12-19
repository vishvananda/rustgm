// Through an expected `Slot<U>`, a borrow of the captured local `k` is still
// bounded by `k` and cannot be returned as `'static`.
enum Slot<T> {
    Full(T),
    Empty,
}

fn first<U, F: FnMut() -> Slot<U>>(mut f: F) -> Slot<U> {
    f()
}

fn lookup() -> Slot<&'static u8> {
    let k = 7u8;
    first(|| {
        let x = 1u8;
        let y = &x;
        let _ = *y;
        Slot::Full(&k)
    })
}

fn main() {
    if let Slot::Empty = lookup() {}
}
