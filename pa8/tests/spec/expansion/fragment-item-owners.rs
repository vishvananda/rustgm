macro_rules! item { ($i:item) => { $i }; }
macro_rules! hidden { ($i:item) => { #[cfg(any())] $i }; }
trait Shape {
    item!(fn sides(&self) -> u8;);
    item!(const CORNERS: u8;);
    item!(type Unit;);
}
struct Square;
impl Shape for Square {
    item!(fn sides(&self) -> u8 { 4 });
    item!(const CORNERS: u8 = 4;);
    item!(type Unit = u8;);
}
hidden!(fn missing(););
item!(#[cfg(any())] static MISSING: u8;);
fn main() {
    let _: <Square as Shape>::Unit = Square.sides() + Square::CORNERS;
}
