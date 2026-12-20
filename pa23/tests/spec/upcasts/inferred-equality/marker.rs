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
trait More: Read<Value = u32> {}
impl More for Byte {}
fn fail(n: u32) -> u32 {
    1 / n
}
fn main() {
    let x = Byte(42);
    let value: &(dyn Read<Value = u32> + Send + Sync) = &x;
    let result: &dyn Read<Value = _> = value;
    if result.read() != 42u32 {
        let _ = fail(0);
    }
}
