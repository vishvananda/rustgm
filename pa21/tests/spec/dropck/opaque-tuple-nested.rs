trait Marker {}
struct Guard<'a>(&'a u8);
impl Marker for Guard<'_> {}
impl Drop for Guard<'_> { fn drop(&mut self) {} }
fn guard(x: &u8) -> impl Marker + '_ { Guard(x) }
fn view(x: &u8) -> impl Copy + '_ { x }
fn change(_: &mut u8) {}
fn main() {
    let mut x = 0;
    let y = 1;
    let pair = ((view(&x),), guard(&y));
    change(&mut x);
}
