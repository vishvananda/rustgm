// The item names the impl's lifetime but borrows the cursor for one call.
struct Reader<'a> {
    bytes: &'a [u8],
}
fn read_all<'a, R, F: FnOnce(&mut Reader<'a>) -> R>(bytes: &'a [u8], read: F) -> R {
    let mut reader = Reader { bytes };
    read(&mut reader)
}
enum Opt<T> {
    Some(T),
    None,
}
impl<T> Opt<T> {
    fn map<U, F: FnOnce(T) -> U>(self, f: F) -> Opt<U> {
        match self {
            Opt::Some(value) => Opt::Some(f(value)),
            Opt::None => Opt::None,
        }
    }
}
trait Conv<T> {
    fn conv(self) -> T;
}
impl<'a> Conv<&'a u8> for &'a [u8] {
    fn conv(self) -> &'a u8 {
        &self[0]
    }
}
struct Chunks<'a> {
    rest: &'a u8,
    own: [u8; 2],
}
trait Advance {
    type Item;
    fn advance(&mut self) -> Opt<Self::Item>;
}
impl<'a> Advance for Chunks<'a> {
    type Item = &'a u8;
    fn advance(&mut self) -> Opt<Self::Item> {
        let own: &[u8] = &self.own;
        Opt::Some(own).map(|x| x.conv())
    }
}
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
fn main() {
    let byte = 5u8;
    let mut chunks = Chunks {
        rest: &byte,
        own: [5, 6],
    };
    check(*chunks.rest == 5);
    check(match chunks.advance() {
        Opt::Some(first) => *first == 5,
        Opt::None => false,
    });
}
