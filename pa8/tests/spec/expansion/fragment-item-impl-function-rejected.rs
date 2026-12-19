macro_rules! item { ($i:item) => { $i }; }
trait Shape { fn sides(&self) -> u8; }
struct Square;
impl Shape for Square {
    item!(fn sides(&self) -> u8;);
}
fn main() {}
