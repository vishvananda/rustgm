enum Undo {
    Object(u32, u8),
    Other,
}
fn bump(x: &mut u32) -> bool {
    *x += 1;
    true
}
fn touch(entry: &mut Undo) -> u8 {
    match entry {
        Undo::Object(id, value) if bump(id) => *value,
        Undo::Object(..) | Undo::Other => 0,
    }
}
fn main() {
    let mut entry = Undo::Object(1, 5);
    let _ = touch(&mut entry);
}
