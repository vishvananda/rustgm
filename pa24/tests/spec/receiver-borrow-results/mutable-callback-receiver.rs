// The automatic `&mut *cursor` borrow is a unique loan held by an `FnMut`
// closure. As with an explicit borrow, it cannot escape the call.
struct Counter {
    value: u8,
}

impl Counter {
    fn slot(&mut self) -> &mut u8 {
        &mut self.value
    }
}

fn read<'a, F: FnMut() -> &'a mut u8>(mut f: F) -> &'a mut u8 {
    f()
}

fn main() {
    let mut counter = Counter { value: 1 };
    let cursor = &mut counter;
    let result = read(|| (*cursor).slot());
    *result += 1;
}
