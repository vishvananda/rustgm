enum Undo {
    Object(u32, u8),
    Other,
}
trait Bump {
    fn bump(&mut self) -> bool;
}
impl Bump for u32 {
    fn bump(&mut self) -> bool {
        *self += 1;
        true
    }
}
fn touch(entry: &mut Undo) -> u8 {
    match entry {
        Undo::Object(id, value) if id.bump() => *value,
        Undo::Object(..) | Undo::Other => 0,
    }
}
fn main() {
    let mut entry = Undo::Object(1, 5);
    let _ = touch(&mut entry);
}
