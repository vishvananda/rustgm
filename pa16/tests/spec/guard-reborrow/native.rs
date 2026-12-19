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
        Undo::Object(id, value)
            if same(
                {
                    check(wanted < 100);
                    id
                },
                wanted + 10,
            ) =>
        {
            *value -= 1;
            *value
        }
        Undo::Object(id, value)
            if wanted > 40 && same(if wanted > 60 { id } else { &0 }, wanted - 41) =>
        {
            *value += 2;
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
        _ => 0,
    }
}
fn check(v: bool) {
    if !v {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
fn main() {
    let mut entry = Undo::Object(3, 5);
    check(touch(&mut entry, 3) == 6);
    check(touch(&mut entry, 1) == 6);
    check(touch(&mut entry, 2) == 7);
    check(touch(&mut entry, 9) == 0);
    let mut low = Undo::Object(12, 4);
    check(touch(&mut low, 2) == 3);
    let mut high = Undo::Object(50, 4);
    check(touch(&mut high, 91) == 6);
    let mut zero = Undo::Object(0, 1);
    check(touch(&mut zero, 41) == 3);
    let mut other = Undo::Other;
    check(touch(&mut other, 3) == 0);
}
