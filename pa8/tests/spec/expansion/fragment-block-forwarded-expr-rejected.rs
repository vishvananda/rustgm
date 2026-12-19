macro_rules! choose { ($b:block) => { 1 }; ($e:expr) => { 2 }; }
macro_rules! forward { ($e:expr) => { choose!($e) }; }
fn main() { let _ = forward!(5); }
