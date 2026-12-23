trait Sample<Mode> {}
impl Sample<bool> for u8 {}
impl Sample<u8> for u16 {}
struct Reading<T: Sample<M>, M>(T, M);
fn main() {
    let low = Reading(3, true);
    let high = Reading(300, 0u8);
    if low.0 != 3 || high.0 != 300 {
        loop {}
    }
}
