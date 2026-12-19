macro_rules! choose { ($i:item) => { 1 }; ($($t:tt)*) => { 2 }; }
macro_rules! forward { ($e:expr) => { choose!($e) }; }
fn main() { let _ = forward!(5); }
