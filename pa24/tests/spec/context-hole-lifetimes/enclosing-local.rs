enum Entry<T> {
    Empty,
    Filled(T),
}
struct Slot<T>(Entry<T>);
impl<T> Slot<T> {
    fn store(&mut self, x: T) {
        self.0 = Entry::Filled(x);
    }
}

fn apply<T, F: FnMut(Slot<T>) -> u8>(mut f: F) -> u8 {
    f(Slot(Entry::Empty))
}

fn main() {
    let byte = 12;
    let got = apply(|mut slot| {
        slot.store(&byte);
        match slot.0 {
            Entry::Filled(x) => *x,
            Entry::Empty => 0,
        }
    });
    let _ = 1 / ((got == 12) as u8);
}
