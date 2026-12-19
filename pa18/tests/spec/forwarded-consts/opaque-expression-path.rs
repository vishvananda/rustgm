fn check(ok: bool) { if !ok { let _ = fail(0u8); } }
fn fail(x: u8) -> u8 { 1 / x }
fn chunk<const N: usize>() -> usize { N }
const WIDTH: usize = 3;
macro_rules! pick { ($e:expr) => { chunk::<$e>() }; }
macro_rules! forward { ($e:expr) => { pick!($e) }; }
fn outer<const N: usize>() -> usize { pick!(N) }
fn main() {
    check(pick!(WIDTH) == 3);
    check(forward!(WIDTH) + outer::<4>() == 7);
}
