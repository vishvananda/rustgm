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
enum Answer<T, E> {
    Yes(T),
    No(E),
}
impl<T, E> Answer<T, E> {
    fn map<U, F: FnOnce(T) -> U>(self, f: F) -> Answer<U, E> {
        match self {
            Answer::Yes(v) => Answer::Yes(f(v)),
            Answer::No(e) => Answer::No(e),
        }
    }
    fn map_err<U, F: FnOnce(E) -> U>(self, f: F) -> Answer<T, U> {
        match self {
            Answer::Yes(v) => Answer::Yes(v),
            Answer::No(e) => Answer::No(f(e)),
        }
    }
}
fn find(v: &Record) -> Answer<&Record, ()> {
    Answer::Yes(v)
}
fn convert<E>(r: &Record, failure: E) -> Answer<&u32, E> {
    find(r)
        .map(<Record as View<u32>>::read)
        .map_err(|_| failure)
}
fn main() {
    let r = Record(3, 4);
    let n = match convert(&r, 0u32) {
        Answer::Yes(x) => *x,
        Answer::No(_) => 0,
    };
    let _ = 1u32 / ((n == 3) as u32);
}
