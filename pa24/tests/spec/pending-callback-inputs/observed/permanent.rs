enum Maybe<T> {
    Some(T),
    None,
}
struct Bin<T>(Maybe<T>);
impl<T> Bin<T> {
    fn new() -> Self {
        Bin(Maybe::None)
    }
    fn empty(&self) -> bool
    where
        T: 'static,
    {
        match self.0 {
            Maybe::Some(_) => false,
            Maybe::None => true,
        }
    }
    fn put(&mut self, value: T) {
        self.0 = Maybe::Some(value);
    }
}
fn check<F: FnOnce(u8) -> bool>(f: F) -> bool {
    f(0)
}
fn read(key: &'static u8) -> &'static u8 {
    let mut bin = Bin::new();
    if check(|_| bin.empty()) {
        bin.put(key);
    }
    match bin.0 {
        Maybe::Some(found) => found,
        Maybe::None => key,
    }
}
static VALUE: u8 = 42;
fn main() {
    let _ = 1 / ((*read(&VALUE) == 42) as u8);
}
