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
fn view(x: &Byte) -> &dyn Read<Value = u32> {
    let object: &dyn Read<Value = _> = x;
    object
}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let x = Byte(42);
    if view(&x).read() != 42 {
        let _ = fail(0);
    }
}
