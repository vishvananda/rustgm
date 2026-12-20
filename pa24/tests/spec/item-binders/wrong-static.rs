trait Parser<I> {
    fn parse(self, input: &mut I) -> u8;
}
impl<I, F: FnMut(&mut I) -> u8> Parser<I> for F {
    fn parse(mut self, input: &mut I) -> u8 {
        self(input)
    }
}
fn any<I>(_: &mut I) -> u8 {
    42
}
fn read<'a>(input: &mut &'a u8) -> u8 {
    any::<&'static u8>.parse(input)
}
fn main() {
    let _ = 1 / ((read(&mut &12) == 42) as u8);
}
