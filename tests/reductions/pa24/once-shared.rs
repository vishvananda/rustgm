fn once<F: FnOnce() -> u8>(f: F) -> F { f }
fn main() {
    let mut v = 1u8;
    let r = &mut v;
    let c = once(move || *r);
    let d = &c;
    d();
}
