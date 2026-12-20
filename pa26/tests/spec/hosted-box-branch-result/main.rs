trait Read {
    fn value(&self) -> u8;
}
struct Number(u8);
impl Read for Number {
    fn value(&self) -> u8 {
        self.0
    }
}
fn select(b: bool, v: Box<dyn Read>) -> u8 {
    #[cfg(wrong)]
    let op = if b { Box::new(8u8) } else { v };
    #[cfg(not(wrong))]
    let op = if b { Box::new(Number(8)) } else { v };
    op.value()
}
fn main() {
    println!(
        "{} {}",
        select(true, Box::new(Number(0))),
        select(false, Box::new(Number(5)))
    );
}
