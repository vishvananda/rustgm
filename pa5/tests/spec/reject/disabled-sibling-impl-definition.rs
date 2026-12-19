struct S;
#[cfg(not(false))]
impl S {
    #[cfg(false)]
    fn f();
    const C: u8;
}
fn main() {}
