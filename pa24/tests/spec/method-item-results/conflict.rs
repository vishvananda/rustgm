trait View<T> {
    fn read(&self) -> &T;
}
struct Record(u32, u8);
impl View<u32> for Record {
    fn read(&self) -> &u32 {
        &self.0
    }
}
impl View<u8> for Record {
    fn read(&self) -> &u8 {
        &self.1
    }
}
struct Wrap<T>(T);
impl<T> Wrap<T> {
    fn map<U, F: FnOnce(T) -> U>(self, f: F) -> Wrap<U> {
        Wrap(f(self.0))
    }
    fn same(self) -> Self {
        self
    }
}
fn convert(r: &Record) -> Wrap<&u8> {
    Wrap(r).map(<Record as View<u32>>::read).same()
}
fn main() {}
