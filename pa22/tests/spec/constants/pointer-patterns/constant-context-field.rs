#[derive(PartialEq)]
struct Entry {
    address: *const u8,
    length: u8,
}
const PENDING: Entry = Entry { address: 1 as *const u8, length: 0 };
// The expanded pattern compares the pointer field.
const ONE: u8 = match (Entry { address: 1 as *const u8, length: 0 }) {
    PENDING => 1,
    _ => 2,
};
fn main() {
    let _ = ONE;
}
