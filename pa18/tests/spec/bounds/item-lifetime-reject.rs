fn check<'a, T: 'a>() -> &'a u8 {
    &7
}
fn retain<U>() {
    let _ = check::<'static, (U, u16)>;
}
fn main() {}
