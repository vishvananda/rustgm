enum Undo {
    Object(u32, u8),
    Other,
}
fn same(x: &u32, y: u32) -> bool {
    *x == y
}
fn touch(entry: &mut Undo, wanted: u32) -> u8 {
    match entry {
        Undo::Object(id, value) if same(id, wanted) => {
            *value += 1;
            *value
        }
        Undo::Object(id, value) if {
            let seen: &u32 = id;
            *seen > wanted
        } =>
        {
            *id -= 1;
            *value
        }
        Undo::Object(..) | Undo::Other => 0,
    }
}
fn main() {
    let mut entry = Undo::Object(3, 5);
    let _ = touch(&mut entry, 3);
    let mut other = Undo::Other;
    let _ = touch(&mut other, 3);
}
