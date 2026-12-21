async fn update(x: &mut u8) { let a = &mut *x; let b = &mut *x; *a = *b; }
fn main() {}
