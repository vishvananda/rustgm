#[unsafe(export_name = concat!())]
extern "C" fn exported(x: i32) -> i32 { x }
fn main() { let _ = exported(1); }
