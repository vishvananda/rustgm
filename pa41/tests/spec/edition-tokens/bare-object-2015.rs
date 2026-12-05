trait Shape {
    fn measure(&self) -> u8;
}
struct Area(u8);
impl Shape for Area {
    fn measure(&self) -> u8 { self.0 }
}
fn use_shape<'a>(shape: &'a Shape) -> &'a Shape {
    shape
}
unsafe extern "C" {
    fn abort() -> !;
}
fn main() {
    let local = Area(42);
    if use_shape(&local).measure() != 42 { unsafe { abort() } }
}
