enum Undo {
    Object(u32, u8),
    Other,
}
fn touch(entry: &mut Undo) -> u8 {
    match entry {
        Undo::Object(id, value) if {
            let seen = id;
            *seen == 1
        } =>
        {
            *value
        }
        Undo::Object(..) | Undo::Other => 0,
    }
}
fn main() {
    let mut entry = Undo::Object(1, 5);
    let _ = touch(&mut entry);
}
