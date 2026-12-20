trait Read {
    fn value(&self) -> u32;
}
impl Read for u32 {
    fn value(&self) -> u32 {
        *self
    }
}
struct Archive<R: ?Sized + Read> {
    ptr: *mut R,
    value: R,
}
struct Entry<'a> {
    item: &'a Archive<dyn Read + 'a>,
}
impl Archive<dyn Read + '_> {
    fn entry<'a>(&'a self) -> Entry<'a> {
        Entry { item: self }
    }
}
fn main() {}
