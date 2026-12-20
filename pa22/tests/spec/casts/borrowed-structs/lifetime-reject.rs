struct Word<'a>(&'a u8);
fn short<'a, 'b: 'a>(word: &'a Word<'b>) -> &'static Word<'b> {
    word as _
}
fn main() {
    let x = 7u8;
    let w = Word(&x);
    let _ = 1 / ((*short(&w).0 == 7) as u8);
}
