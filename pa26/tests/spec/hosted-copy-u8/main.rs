#[derive(Clone)]
struct Wrap(u8);
impl Copy for Wrap {}
fn main() { let w = Wrap(9); let x = w; let _ = (w, x); }
