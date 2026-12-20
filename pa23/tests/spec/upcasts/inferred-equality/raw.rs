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
    let value: *const dyn More = &x;
    let result: *const dyn Read<Value = _> = value;
    // SAFETY: The upcast keeps a shared pointer to x, which is still live.
    if unsafe { (*result).read() } != 42u32 {
        let _ = fail(0);
    }
}
