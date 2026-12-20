trait Read<I, O> {
    fn read(&mut self, input: I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn read(&mut self, mut input: I) -> O {
        self(&mut input)
    }
}
fn word<'a>(i: &mut &'a [u8]) -> &'a [u8] {
    *i
}
fn use_word() -> &'static [u8] {
    let data = [7u8, 12];
    word.read(&data)
}
fn main() {
    let _ = 1 / ((use_word()[0] == 7) as u8);
}
