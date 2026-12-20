trait Read<I, O> {
    fn read(&mut self, input: I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn read(&mut self, mut input: I) -> O {
        self(&mut input)
    }
}
fn word(i: &mut &mut [u8]) -> u8 {
    i[0]
}
fn use_word() -> u8 {
    let mut data = [7u8, 12];
    word.read(&mut data)
}
fn main() {
    let _ = 1 / ((use_word() == 7) as u8);
}
