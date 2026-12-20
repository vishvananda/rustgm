struct Held<'a>(&'a mut u32);
impl<'a> Drop for Held<'a> {
    fn drop(&mut self) {
        *self.0 += 1;
    }
}
fn consume(_value: Held<'_>) {}
fn update(value: &mut u32, take: bool) {
    let held = Held(value);
    if take {
        if *held.0 == 3 {
            consume(held);
        }
        *value *= 2;
    }
}
fn main() {
    let mut n = 3;
    update(&mut n, true);
    let _ = 1u32 / ((n == 8) as u32);
    update(&mut n, false);
    let _ = 1u32 / ((n == 9) as u32);
}
