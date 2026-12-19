mod sizes { pub const WIDTH: usize = 3; }
fn chunk<const N: usize>() -> usize { N }
macro_rules! pick { ($e:expr) => { chunk::<$e>() }; }
fn main() { let _ = pick!(sizes::WIDTH); }
