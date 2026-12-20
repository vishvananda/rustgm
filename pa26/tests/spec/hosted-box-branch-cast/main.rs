trait Read {
    fn value(&self) -> u8;
}
#[derive(Clone, Copy)]
struct Number(u8);
struct Zero;
impl Read for Number {
    fn value(&self) -> u8 {
        self.0
    }
}
impl Read for Zero {
    fn value(&self) -> u8 {
        0
    }
}
fn select(n: Option<Number>) -> u8 {
    #[cfg(wrong)]
    let _: Box<dyn Read> = if let Some(x) = n {
        Box::new(x.0) as _
    } else {
        Box::new(Zero)
    };
    let value: Box<dyn Read> = if let Some(x) = n {
        Box::new(x) as _
    } else {
        Box::new(Zero)
    };
    value.value()
}
fn main() {
    println!("{} {}", select(Some(Number(8))), select(None));
}
