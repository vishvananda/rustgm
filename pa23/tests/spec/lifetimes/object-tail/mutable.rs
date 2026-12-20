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
    item: &'a mut Archive<dyn Read + 'a>,
}
impl Archive<dyn Read + '_> {
    fn entry<'a>(&'a mut self) -> Entry<'a> {
        Entry { item: self }
    }
}
fn main() {
    let mut a = Archive { value: 42u32 };
    let b: &mut Archive<dyn Read> = &mut a;
    let v = b.entry().item.value.value();
    if v != 42 {
        let _ = fail(0);
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
