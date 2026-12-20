trait Read {
    type Value;
    fn read(&self) -> Self::Value;
}
struct Byte(u32);
impl Read for Byte {
    type Value = u32;
    fn read(&self) -> u32 {
        self.0
    }
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let x = Byte(42);
    if (&x as &dyn Read<Value = _>).read() != 42u32 {
        let _ = fail(0);
    }
}
