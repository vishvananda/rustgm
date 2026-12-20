trait Read<I, O> {
    fn read(self, input: I) -> O;
}
struct Byte;
impl Read<&u8, u8> for Byte {
    fn read(self, input: &u8) -> u8 {
        *input
    }
}

struct SizedReader<P, I, O>(P, fn(I) -> O);

fn build<I, O, P: Read<I, O>>(p: P) -> SizedReader<P, I, O> {
    fn unused<I, O>(_: I) -> O {
        loop {}
    }
    SizedReader(p, unused::<I, O>)
}
impl<P: Read<I, O>, I, O> Read<I, O> for SizedReader<P, I, O> {
    fn read(self, input: I) -> O {
        self.0.read(input)
    }
}
fn number<'a>() -> impl Read<&'a u8, u8> {
    build(Byte)
}
fn main() {
    let v = 3;
    let _ = 1 / ((number().read(&v) == 3) as u8);
}
