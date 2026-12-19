// `converted` in `tail-names-lifetime.rs` without its `'t: 's` bound.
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
fn unrelated<'s, 't>(bytes: &'t [u8], _other: &'s u8) -> &'s u8 {
    read_all(bytes, |input| input.bytes.conv())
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
    let bytes = [5u8, 6];
    let other = 9u8;
    check(*unrelated(&bytes, &other) == 5);
}
