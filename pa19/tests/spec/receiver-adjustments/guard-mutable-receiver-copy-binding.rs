trait Bump {
    fn bump(&mut self) -> bool;
}
impl Bump for u32 {
    fn bump(&mut self) -> bool {
        *self += 1;
        true
    }
}
enum Slot {
    Full(u32),
    Empty,
}
fn touch(slot: Slot) -> u32 {
    match slot {
        Slot::Full(mut n) if n.bump() => {
            n += 1;
            n
        }
        Slot::Full(_) | Slot::Empty => 0,
    }
}
fn main() {
    let _ = touch(Slot::Full(1));
}
