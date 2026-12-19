mod holder { extern crate provider; }
fn main() { let _ = crate::holder::provider::call_f!(); }
