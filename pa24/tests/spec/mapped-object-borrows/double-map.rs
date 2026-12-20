trait Read {
    fn read(&self) -> u8;
}
impl Read for &u8 {
    fn read(&self) -> u8 {
        **self
    }
}
struct Entry<T>(T);
impl<T> Entry<T> {
    fn map<U, F: FnOnce(T) -> U>(self, apply: F) -> Entry<U> {
        Entry(apply(self.0))
    }
}
fn view<'a>(input: &'a &'a u8) -> Entry<&'a (dyn Read + 'a)> {
    Entry(input).map(|p| p).map(|x| x as &dyn Read)
}
fn main() {
    let v = 17;
    let r = &v;
    let out = view(&r);
    let _ = 1 / ((out.0.read() == 17) as u8);
}
