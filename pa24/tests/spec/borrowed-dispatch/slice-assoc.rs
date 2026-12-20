trait Read<I, O>
where
    I: Input,
{
    fn read(&mut self, input: I) -> (O, I::Err);
}
impl<I: Input, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn read(&mut self, mut input: I) -> (O, I::Err) {
        (self(&mut input), input.err())
    }
}
fn word(i: &mut &[u8]) -> u8 {
    i[0]
}
fn use_word() -> u8 {
    let data = [7u8, 12];
    word.read(&data).0
}
fn main() {
    let _ = 1 / ((use_word() == 7) as u8);
}

trait Input {
    type Err;
    fn err(&self) -> Self::Err;
}
impl<'a> Input for &'a [u8] {
    type Err = u8;
    fn err(&self) -> u8 {
        1
    }
}
