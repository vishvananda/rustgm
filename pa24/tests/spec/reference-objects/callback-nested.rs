fn run<'a>(f: &dyn Fn(&dyn Fn() -> &'a u8) -> &'a u8) -> &'a u8 { f(&|| &3) }
fn main() {}
