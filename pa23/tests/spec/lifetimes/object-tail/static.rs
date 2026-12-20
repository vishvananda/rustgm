trait Read {
    fn value(&self) -> u32;
}
impl Read for u32 {
    fn value(&self) -> u32 {
        *self
    }
}
struct Archive<R: ?Sized + Read> {
    value: R,
}
struct Entry<'a> {
    item: &'a Archive<dyn Read + 'static>,
}
impl Archive<dyn Read + '_> {
    fn entry<'a>(&'a self) -> Entry<'a> {
        Entry { item: self }
    }
}
fn main() {
    let a = Archive { value: 42u32 };
    let b: &Archive<dyn Read> = &a;
    let v = b.entry().item.value.value();
    if v != 42 {
        let _ = fail(0);
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
