struct Counter(u32);
impl Counter {
    fn bump(&mut self) -> bool {
        self.0 += 1;
        true
    }
}
enum Slot {
    Full(Counter),
    Empty,
}
fn touch(slot: &mut Slot) -> u32 {
    match slot {
        Slot::Full(inner) if inner.bump() => inner.0,
        Slot::Full(_) | Slot::Empty => 0,
    }
}
fn main() {
    let mut slot = Slot::Full(Counter(1));
    let _ = touch(&mut slot);
}
