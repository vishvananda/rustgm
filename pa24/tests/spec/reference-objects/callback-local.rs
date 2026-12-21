fn run<'a>(f: &dyn Fn(&dyn Fn() -> &'a u8) -> &'a u8) -> &'a u8 { let n = 3u8; f(&|| &n) }
fn main() {}
