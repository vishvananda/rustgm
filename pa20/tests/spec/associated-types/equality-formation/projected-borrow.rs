trait View {
    type Item;
}

enum Slot<T> {
    Empty,
    Full(T),
}

impl<T> Slot<T> {
    fn borrow(&self) -> Slot<&T> {
        match self {
            Slot::Empty => Slot::Empty,
            Slot::Full(item) => Slot::Full(item),
        }
    }
}

fn read<'a, T: View>(slot: &'a Slot<T::Item>) -> Slot<&'a T::Item> {
    slot.borrow()
}

impl View for u8 {
    type Item = u8;
}
fn main() {
    let slot = Slot::Full(7);
    let value = match read::<u8>(&slot) {
        Slot::Full(x) => *x,
        Slot::Empty => 0,
    };
    let _ = 1 / ((value == 7) as u8);
}
