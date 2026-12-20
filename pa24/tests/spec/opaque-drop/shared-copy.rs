struct Holder(u8);
fn make<'a>(ptr: &'a u8) -> impl Fn() + Copy + 'a {
    move || {
        let _n = *ptr;
    }
}
fn take(h: Holder) -> Holder {
    let change = make(&h.0);
    change();
    h
}
fn main() {
    let _ = 1 / ((take(Holder(7)).0 == 7) as u8);
}
