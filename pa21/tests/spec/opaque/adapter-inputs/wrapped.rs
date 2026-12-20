trait Read<I, O> {
    fn read(self, input: I) -> O;
}

struct Byte;
impl Read<&u8, u8> for Byte {
    fn read(self, input: &u8) -> u8 {
        *input
    }
}

fn wrapped<'a, P: Read<&'a u8, O>, O>(p: P) -> impl Read<&'a u8, O> {
    p
}
fn forward<'a, P: Read<&'a u8, O>, O>(p: P) -> impl Read<&'a u8, O> {
    wrapped(p)
}
fn accept<'a, O, P: Read<&'a u8, O>>(reader: P, i: &'a u8) -> u8 {
    let _ = reader.read(i);
    *i
}
fn main() {
    let v = 3;
    let _ = 1 / ((accept(wrapped(Byte), &v) == 3) as u8);
}
