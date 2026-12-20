struct Holder(u8);
fn make<'a>(ptr: &'a mut u8) -> impl FnMut() + 'a {
    move || *ptr += 1
}
fn take(mut h: Holder) -> Holder {
    {
        let mut change = make(&mut h.0);
        change();
    }
    h
}
fn main() {
    let _ = 1 / ((take(Holder(7)).0 == 8) as u8);
}
