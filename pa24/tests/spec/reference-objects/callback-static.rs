fn use_it<'a>(f: &dyn Fn(&'a u8) -> u8, x: &'a u8) -> u8 { f(x) }
fn run(f: &dyn Fn(&'static u8) -> u8) { let n = 2u8; use_it(f, &n); }
fn main() {}
