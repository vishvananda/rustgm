pub fn r()->u8{ let x = const{ const{&7u8} }; let y = const{&5u8}; *x + *y }

fn main() { let _ = r(); }
