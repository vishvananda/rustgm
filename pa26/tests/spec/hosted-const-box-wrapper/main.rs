struct Entry {
    value: u16,
}
struct Wrapper(Entry);
impl std::ops::Deref for Wrapper {
    type Target = Entry;
    fn deref(&self) -> &Entry {
        &self.0
    }
}
const fn inspect(entry: &Box<Wrapper>) -> u16 {
    entry.value
}
fn main() {
    let entry = Box::new(Wrapper(Entry { value: 17 }));
    assert_eq!(inspect(&entry), 17);
}
