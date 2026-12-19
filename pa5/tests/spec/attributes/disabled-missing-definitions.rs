#[cfg(false)]
fn f();
#[cfg(false)]
const X: i32;
#[cfg(false)]
static Y: i32;
#[cfg(false)]
type Z;
#[cfg_attr(all(), cfg(false))]
fn g();
struct S;
impl S {
    #[cfg(false)]
    fn h();
    #[cfg(false)]
    const C: u8;
}
#[cfg(false)]
impl S {
    fn i();
}
#[cfg(false)]
mod m {
    fn j();
}
unsafe extern "C" {
    #[cfg(false)]
    fn k() {}
    #[cfg(false)]
    static W: i32 = 1;
}
fn main() {
    #[cfg(false)]
    fn l();
}
