struct Word<'a>(&'a u8);
fn short<'a, 'b: 'a>(word: &'a Word<'b>) -> &'a Word<'a> {
    word as &'a Word<'a>
}
fn main() {
    let x = 7u8;
    let w = Word(&x);
    let _ = 1 / ((*short(&w).0 == 7) as u8);
}
