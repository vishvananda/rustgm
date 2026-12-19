// A closure call is its creator's tail, so the declared return type fixes the
// closure's result lifetime before its body is checked.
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
fn direct<'s>(bytes: &'s [u8]) -> &'s u8 {
    read_all(bytes, |input| &input.bytes[0])
}
// The input may outlive the lifetime the creator returns.
fn shorter<'s, 't: 's>(bytes: &'t [u8], _other: &'s u8) -> &'s u8 {
    read_all(bytes, |input| &input.bytes[0])
}
fn converted<'s, 't: 's>(bytes: &'t [u8], _other: &'s u8) -> &'s u8 {
    read_all(bytes, |input| input.bytes.conv())
}
struct Chunks<'a> {
    rest: &'a [u8],
    done: bool,
}
impl<'a> Chunks<'a> {
    fn next_slice(&mut self) -> Opt<&'a [u8]> {
        if self.done {
            Opt::None
        } else {
            self.done = true;
            Opt::Some(self.rest)
        }
    }
}
trait Advance {
    type Item;
    fn advance(&mut self) -> Opt<Self::Item>;
}
// ring's `AsChunksIter::next`: the item names the impl's lifetime.
impl<'a> Advance for Chunks<'a> {
    type Item = &'a u8;
    fn advance(&mut self) -> Opt<Self::Item> {
        self.next_slice().map(|x| x.conv())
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
    let bytes = [5u8, 6];
    let kept;
    {
        let other = 9u8;
        check(*shorter(&bytes, &other) == 5);
        check(*converted(&bytes, &other) == 5);
        let mut chunks = Chunks {
            rest: &bytes,
            done: false,
        };
        // The item outlives the cursor it came from.
        kept = chunks.advance();
        check(match chunks.advance() {
            Opt::Some(_) => false,
            Opt::None => true,
        });
    }
    check(match kept {
        Opt::Some(first) => *first == 5,
        Opt::None => false,
    });
    check(*direct(&bytes) == 5);
}
