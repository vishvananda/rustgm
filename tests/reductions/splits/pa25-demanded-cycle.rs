const fn f<const N:u8>()->u8{const{f::<N>()}}pub fn run()->u8{ f::<2>() }

fn main() { let _ = run(); }
