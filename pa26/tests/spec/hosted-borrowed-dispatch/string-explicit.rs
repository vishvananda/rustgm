trait Read<I, O> {
    fn read(&mut self, input: I) -> O;
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {
    fn read(&mut self, mut input: I) -> O {
        self(&mut input)
    }
}
fn word(i: &mut &str) -> u8 {
    i.len() as u8
}
fn use_word() -> u8 {
    let data = String::from("example");
    word.read(data.as_str())
}
fn main() {
    let _ = 1 / ((use_word() == 7) as u8);
}
