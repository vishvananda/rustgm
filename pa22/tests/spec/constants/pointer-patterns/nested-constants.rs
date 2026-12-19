fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
const UNINIT: *const u8 = 1 as *const u8;
enum Slot {
    Full(*const u8),
    Empty,
}
// A constant aggregate expands into a pattern over each field, here with a
// pointer field beside an integer.
#[derive(PartialEq)]
struct Entry {
    address: *const u8,
    length: u8,
}
const PENDING: Entry = Entry { address: 1 as *const u8, length: 0 };
fn pending(slot: Slot) -> bool {
    match slot {
        Slot::Full(UNINIT) | Slot::Empty => true,
        Slot::Full(_) => false,
    }
}
fn entry(entry: Entry) -> u8 {
    match entry {
        PENDING => 1,
        Entry { length: 0, .. } => 2,
        _ => 3,
    }
}
fn main() {
    let value = 7u8;
    let real = &value as *const u8;
    check(pending(Slot::Full(1 as *const u8)));
    check(pending(Slot::Empty));
    check(!pending(Slot::Full(real)));
    check(entry(Entry { address: 1 as *const u8, length: 0 }) == 1);
    check(entry(Entry { address: real, length: 0 }) == 2);
    check(entry(Entry { address: 1 as *const u8, length: 4 }) == 3);
}
