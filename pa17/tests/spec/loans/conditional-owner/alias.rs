struct View<'a>(&'a u32);
impl Drop for View<'_> {
    fn drop(&mut self) {
        let _ = *self.0;
    }
}
fn consume(_value: View<'_>) {}
fn positive(slot: &mut &u32) -> bool {
    **slot > 0
}
fn change(value: &mut u32) {
    let held = View(value);
    let mut slot = held.0;
    if positive(&mut slot) {
        consume(held);
        *value = 5;
        let _ = *slot;
    }
}
fn main() {
    let mut n = 1;
    change(&mut n);
    let _ = 1u32 / ((n == 5) as u32);
}
