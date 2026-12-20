struct Word<'a>(&'a u8);
fn short<'a, 'b: 'a>(word: &'a mut Word<'b>) -> &'a mut Word<'a> {
    word as _
}
fn main() {
    let x = 7u8;
    let mut w = Word(&x);
    let _ = 1 / ((*short(&mut w).0 == 7) as u8);
}
