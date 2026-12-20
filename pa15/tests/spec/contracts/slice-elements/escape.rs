fn cursor<'a>(input: &mut &'a [&'a u8]) -> &'a u8 {
    input[1]
}
fn read(words: &[&'static u8]) -> &'static u8 {
    let mut rest = &*words;
    cursor(&mut rest)
}
fn main() {}
