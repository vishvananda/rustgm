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
fn call<'a>(i: &'a [u8; 2]) -> &'static [u8] {
    word.read(i)
}
fn use_word() -> u8 {
    let data = [7u8, 12];
    call(&data)[0]
}
fn main() {
    let _ = 1 / ((use_word() == 7) as u8);
}
