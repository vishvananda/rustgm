struct Work<F>(F);
trait Job {
    fn execute(self) -> u32;
}
impl<F: FnOnce(bool) -> u32 + Send> Job for Work<F> {
    fn execute(self) -> u32 {
        (self.0)(true)
    }
}
fn wrap<F: FnOnce(u32) -> u32>(f: F) -> impl FnOnce(bool) -> u32 {
    let address = 0 as *const u8;
    move |ok| f(if ok { 4 } else { address as u32 })
}
fn run<F: FnOnce(u32) -> u32 + Send>(f: F) -> u32 {
    Work(wrap(f)).execute()
}
fn main() {
    let offset = 3;
    let value = run(|n| n + offset);
    let _ = 1 / ((value == 7) as u32);
}
