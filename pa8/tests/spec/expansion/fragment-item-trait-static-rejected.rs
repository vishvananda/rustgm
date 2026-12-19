macro_rules! item { ($i:item) => { $i }; }
trait Shape {
    item!(static SIDES: u8;);
}
fn main() {}
