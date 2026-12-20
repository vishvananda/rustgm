struct Entry {
    value: u16,
}
const fn value(entry: &Entry) -> u16 {
    entry.value
}
const fn inspect(entry: &Box<Entry>) -> u16 {
    value(std::ops::Deref::deref(entry))
}
fn main() {
    let role = Box::new(Entry { value: 17 });
    assert_eq!(inspect(&role), 17);
}
