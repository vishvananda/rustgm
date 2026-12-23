fn check<'a, T: 'a>() -> &'a u8 {
    &7
}
fn retain<U: 'static>() {
    let read = check::<'static, (U, u16)>;
    let _ = 1 / ((*read() == 7) as u8);
}
fn main() {
    retain::<u8>();
}
