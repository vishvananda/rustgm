struct Entry {
    code: u8,
    count: u32,
}
type Receipt = Entry;

fn main() {
    let entry = Entry { code: 3, count: 42 };
    let Receipt { code, count: n } = entry;
    let _ = 1 / ((code == 3 && n == 42) as u32);
}
