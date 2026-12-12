fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
const BYTES: &[u8] = &[240, 159, 166, 128];
const R: &&[u8] = &&BYTES;
fn main() {
    check(match *R {
        [240, 159, 166, 128] => true,
        _ => false,
    });
}
