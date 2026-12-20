struct Entry {
    value: u16,
}
const fn inspect(entry: Option<&Box<Entry>>) -> u16 {
    match entry {
        Some(stored) => stored.value,
        None => 9,
    }
}
const FIRST: u16 = inspect(None);
fn main() {
    let role = Box::new(Entry { value: 17 });
    assert_eq!(inspect(Some(&role)) + FIRST, 26);
}
