trait Source {
    type Item;
}
struct Bytes;
impl Source for Bytes {
    type Item = u8;
}

#[cfg_attr(not(noncopy), derive(Clone, Copy))]
struct Slot<T>(T);

impl<T> Slot<T> {
    fn get(self) -> T {
        self.0
    }
}

fn twice<T, F: Fn() -> T>(read: F) -> (T, T) {
    (read(), read())
}

fn visit<S: Source>(item: &mut S::Item) {
    let ptr = item as *mut S::Item;
    let slot = Slot(ptr);
    let (first, second) = twice(move || slot.get());
    assert_eq!(first, ptr);
    assert_eq!(second, ptr);
}

fn main() {
    visit::<Bytes>(&mut 42);
}
