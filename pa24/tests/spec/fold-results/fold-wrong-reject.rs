struct Text(u8);
impl Text {
    fn new() -> Self {
        Self(0)
    }
    fn empty(&self) -> bool {
        self.0 == 0
    }
    fn push(&mut self, value: u8) {
        self.0 += value;
    }
}
fn fold<R, Init: FnMut() -> R, Op: FnMut(R, u8) -> R>(mut init: Init, mut op: Op) -> R {
    op(init(), 4)
}
fn main() {
    let out = fold(Text::new, |mut result, n| {
        if result.empty() {
            result.push(n as u16);
        }
        result
    });
    let _ = 1 / ((out.0 == 4) as u8);
}
